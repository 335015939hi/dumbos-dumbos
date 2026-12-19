#define _GNU_SOURCE

#include <curl/curl.h>

#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <unistd.h>

#include "../../common.h"
#include "websocket.h"

#if LIBCURL_VERSION_NUM < 0x075600
#error "The WebSocket tunnel requires libcurl 7.86.0 or newer"
#endif

#define MAX_STREAMS 128
#define TCP_BUFFER_SIZE (16 * 1024)
#define MAX_PENDING_TCP (256 * 1024)
#define MAX_PENDING_WEBSOCKET (4 * 1024 * 1024)
#define MAX_WEBSOCKET_MESSAGE (64 * 1024)

#ifndef POLLRDHUP
#define POLLRDHUP 0
#endif

struct ws_frame {
  struct ws_frame *next;
  size_t length;
  size_t offset;
  unsigned char data[];
};

struct tcp_chunk {
  struct tcp_chunk *next;
  size_t length;
  size_t offset;
  unsigned char data[];
};

struct tunnel_stream {
  uint32_t id;
  int fd;
  struct tcp_chunk *to_tcp_head;
  struct tcp_chunk *to_tcp_tail;
  size_t to_tcp_bytes;
  bool local_fin_sent;
  bool remote_fin_received;
  bool remote_fin_applied;
};

static int flush_tcp_queue(struct tunnel_stream *stream);

static struct ws_frame *ws_head = NULL;
static struct ws_frame *ws_tail = NULL;
static size_t ws_pending_bytes = 0;

static int find_stream_by_id(const struct tunnel_stream *streams, size_t count,
                             uint32_t id) {
  for (size_t i = 0; i < count; i++) {
    if (streams[i].id == id)
      return (int)i;
  }
  return -1;
}

static int find_stream_by_fd(const struct tunnel_stream *streams, size_t count,
                             int fd) {
  for (size_t i = 0; i < count; i++) {
    if (streams[i].fd == fd)
      return (int)i;
  }
  return -1;
}

static void free_tcp_chunks(struct tunnel_stream *stream) {
  struct tcp_chunk *chunk = stream->to_tcp_head;
  while (chunk != NULL) {
    struct tcp_chunk *next = chunk->next;
    free(chunk);
    chunk = next;
  }
  stream->to_tcp_head = NULL;
  stream->to_tcp_tail = NULL;
  stream->to_tcp_bytes = 0;
}

static void remove_stream(struct tunnel_stream *streams, size_t *count,
                          size_t index) {
  if (index >= *count)
    return;

  close(streams[index].fd);
  free_tcp_chunks(&streams[index]);

  if (index + 1 < *count) {
    memmove(&streams[index], &streams[index + 1],
            (*count - index - 1) * sizeof(streams[0]));
  }
  (*count)--;
}

static void clear_streams(struct tunnel_stream *streams, size_t *count) {
  while (*count > 0)
    remove_stream(streams, count, *count - 1);
}

static void clear_ws_queue(void) {
  while (ws_head != NULL) {
    struct ws_frame *next = ws_head->next;
    free(ws_head);
    ws_head = next;
  }
  ws_tail = NULL;
  ws_pending_bytes = 0;
}

static int queue_ws_frame(uint8_t type, uint32_t stream_id,
                          const void *payload, size_t payload_length) {
  if (payload_length > MAX_WEBSOCKET_MESSAGE - 5 ||
      ws_pending_bytes > MAX_PENDING_WEBSOCKET - (payload_length + 5)) {
    errno = ENOBUFS;
    return -1;
  }

  struct ws_frame *frame = malloc(sizeof(*frame) + payload_length + 5);
  if (frame == NULL)
    return -1;

  frame->next = NULL;
  frame->length = payload_length + 5;
  frame->offset = 0;
  frame->data[0] = type;
  frame->data[1] = (unsigned char)(stream_id >> 24);
  frame->data[2] = (unsigned char)(stream_id >> 16);
  frame->data[3] = (unsigned char)(stream_id >> 8);
  frame->data[4] = (unsigned char)stream_id;
  if (payload_length != 0)
    memcpy(frame->data + 5, payload, payload_length);

  if (ws_tail == NULL)
    ws_head = frame;
  else
    ws_tail->next = frame;
  ws_tail = frame;
  ws_pending_bytes += frame->length;
  return 0;
}

static int flush_ws_queue(CURL *curl) {
  while (ws_head != NULL) {
    struct ws_frame *frame = ws_head;
    size_t sent = 0;
    CURLcode rc = curl_ws_send(curl, frame->data + frame->offset,
                               frame->length - frame->offset, &sent, 0,
                               CURLWS_BINARY);

    // Account for exactly what libcurl reports as consumed before handling
    // CURLE_AGAIN. That status normally consumes nothing, but sent remains
    // the authoritative count of bytes accepted by libcurl.
    if (sent > frame->length - frame->offset) {
      errno = EPROTO;
      return -1;
    }
    if (sent != 0) {
      frame->offset += sent;
      ws_pending_bytes -= sent;
    }

    if (frame->offset == frame->length) {
      ws_head = frame->next;
      if (ws_head == NULL)
        ws_tail = NULL;
      free(frame);
    }

    if (rc == CURLE_AGAIN)
      return 0;
    if (rc != CURLE_OK) {
      LOG_ERR("curl_ws_send failed: %s", curl_easy_strerror(rc));
      errno = EIO;
      return -1;
    }
    if (sent == 0)
      return 0;
  }
  return 0;
}

static int append_tcp_data(struct tunnel_stream *stream, const void *data,
                           size_t length) {
  if (length == 0)
    return 0;
  if (length > MAX_PENDING_TCP ||
      stream->to_tcp_bytes > MAX_PENDING_TCP - length) {
    errno = ENOBUFS;
    return -1;
  }

  struct tcp_chunk *chunk = malloc(sizeof(*chunk) + length);
  if (chunk == NULL)
    return -1;

  chunk->next = NULL;
  chunk->length = length;
  chunk->offset = 0;
  memcpy(chunk->data, data, length);

  if (stream->to_tcp_tail == NULL)
    stream->to_tcp_head = chunk;
  else
    stream->to_tcp_tail->next = chunk;
  stream->to_tcp_tail = chunk;
  stream->to_tcp_bytes += length;
  return 0;
}

static int connect_forwarded_service(void) {
  int fd = socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC, 0);
  if (fd < 0)
    return -1;

  int flags = fcntl(fd, F_GETFL, 0);
  if (flags < 0 || fcntl(fd, F_SETFL, flags | O_NONBLOCK) < 0) {
    int saved_errno = errno;
    close(fd);
    errno = saved_errno;
    return -1;
  }

  struct sockaddr_in address;
  memset(&address, 0, sizeof(address));
  address.sin_family = AF_INET;
  address.sin_port = htons(DUMB_WEBSOCKET_TUNNEL_FORWARDED_PORT);
  address.sin_addr.s_addr = htonl(INADDR_LOOPBACK);

  int result = connect(fd, (struct sockaddr *)&address, sizeof(address));
  if (result < 0 && errno != EINPROGRESS && errno != EALREADY &&
      errno != EINTR && errno != EISCONN) {
    int saved_errno = errno;
    close(fd);
    errno = saved_errno;
    return -1;
  }

  if (result < 0 && errno != EISCONN) {
    struct pollfd poll_fd = {
        .fd = fd,
        .events = POLLOUT,
        .revents = 0,
    };
    int ready;
    do {
      ready = poll(&poll_fd, 1, 3000);
    } while (ready < 0 && errno == EINTR);

    if (ready <= 0) {
      int saved_errno = ready == 0 ? ETIMEDOUT : errno;
      close(fd);
      errno = saved_errno;
      return -1;
    }

    int socket_error = 0;
    socklen_t socket_error_length = sizeof(socket_error);
    if (getsockopt(fd, SOL_SOCKET, SO_ERROR, &socket_error,
                   &socket_error_length) < 0) {
      int saved_errno = errno;
      close(fd);
      errno = saved_errno;
      return -1;
    }
    if (socket_error != 0) {
      close(fd);
      errno = socket_error;
      return -1;
    }
  }

  return fd;
}

static int handle_ws_message(struct tunnel_stream *streams, size_t *count,
                             const unsigned char *data, size_t length) {
  if (length < 5) {
    errno = EPROTO;
    return -1;
  }

  uint8_t type = data[0];
  uint32_t id = ((uint32_t)data[1] << 24) |
                ((uint32_t)data[2] << 16) |
                ((uint32_t)data[3] << 8) | (uint32_t)data[4];
  const unsigned char *payload = data + 5;
  size_t payload_length = length - 5;
  int index = find_stream_by_id(streams, *count, id);

  switch (type) {
  case DUMB_WS_FRAME_OPEN: {
    if (payload_length != 0) {
      errno = EPROTO;
      return -1;
    }
    if (index >= 0) {
      static const char reason[] = "duplicate stream ID";
      return queue_ws_frame(DUMB_WS_FRAME_OPEN_ERR, id, reason,
                            sizeof(reason) - 1);
    }
    if (*count >= MAX_STREAMS) {
      static const char reason[] = "too many open streams";
      return queue_ws_frame(DUMB_WS_FRAME_OPEN_ERR, id, reason,
                            sizeof(reason) - 1);
    }

    int fd = connect_forwarded_service();
    if (fd < 0) {
      char reason[128];
      const char *message = strerror(errno);
      size_t reason_length = strnlen(message, sizeof(reason) - 1);
      memcpy(reason, message, reason_length);
      reason[reason_length] = '\0';
      return queue_ws_frame(DUMB_WS_FRAME_OPEN_ERR, id, reason,
                            reason_length);
    }

    streams[*count] = (struct tunnel_stream){
        .id = id,
        .fd = fd,
        .to_tcp_head = NULL,
        .to_tcp_tail = NULL,
        .to_tcp_bytes = 0,
        .local_fin_sent = false,
        .remote_fin_received = false,
        .remote_fin_applied = false,
    };
    (*count)++;
    if (queue_ws_frame(DUMB_WS_FRAME_OPEN_OK, id, NULL, 0) < 0) {
      remove_stream(streams, count, *count - 1);
      return -1;
    }
    return 0;
  }

  case DUMB_WS_FRAME_DATA:
    if (index < 0)
      return 0;
    if (streams[index].remote_fin_received) {
      queue_ws_frame(DUMB_WS_FRAME_CLOSE, id, NULL, 0);
      remove_stream(streams, count, (size_t)index);
      return 0;
    }
    if (append_tcp_data(&streams[index], payload, payload_length) < 0) {
      queue_ws_frame(DUMB_WS_FRAME_CLOSE, id, NULL, 0);
      remove_stream(streams, count, (size_t)index);
    }
    return 0;

  case DUMB_WS_FRAME_FIN:
    if (payload_length != 0) {
      errno = EPROTO;
      return -1;
    }
    if (index < 0)
      return 0;
    if (!streams[index].remote_fin_received) {
      streams[index].remote_fin_received = true;
      if (flush_tcp_queue(&streams[index]) < 0) {
        queue_ws_frame(DUMB_WS_FRAME_CLOSE, id, NULL, 0);
        remove_stream(streams, count, (size_t)index);
      }
    }
    return 0;

  case DUMB_WS_FRAME_CLOSE:
    if (payload_length != 0) {
      errno = EPROTO;
      return -1;
    }
    if (index >= 0)
      remove_stream(streams, count, (size_t)index);
    return 0;

  default:
    errno = EPROTO;
    return -1;
  }
}

struct ws_rx_buffer {
  unsigned char data[MAX_WEBSOCKET_MESSAGE];
  size_t length;
  bool active;
  bool binary;
};

static int receive_ws_messages(CURL *curl, struct tunnel_stream *streams,
                               size_t *count, struct ws_rx_buffer *rx) {
  unsigned char chunk[16 * 1024];

  for (;;) {
    size_t received = 0;
    const struct curl_ws_frame *meta = NULL;
    CURLcode rc = curl_ws_recv(curl, chunk, sizeof(chunk), &received, &meta);

    if (rc == CURLE_AGAIN)
      return 0;
    if (rc != CURLE_OK) {
      LOG_WARN("WebSocket receive ended: %s", curl_easy_strerror(rc));
      errno = ECONNRESET;
      return -1;
    }
    if (meta == NULL) {
      errno = EPROTO;
      return -1;
    }

    const unsigned int flags = (unsigned int)meta->flags;

    // Control frames may arrive between fragments of a data message. They
    // must not be appended to the partially reassembled tunnel packet.
    if (flags & CURLWS_CLOSE) {
      size_t sent = 0;
      CURLcode close_rc = curl_ws_send(curl, "", 0, &sent, 0, CURLWS_CLOSE);
      if (close_rc != CURLE_OK && close_rc != CURLE_AGAIN)
        LOG_WARN("replying to WebSocket close failed: %s",
                 curl_easy_strerror(close_rc));
      errno = ECONNRESET;
      return -1;
    }
    if (flags & (CURLWS_PING | CURLWS_PONG)) {
      // libcurl automatically replies to PING unless CURLWS_NOAUTOPONG is set.
      // Drain any partial control-frame payload and leave data reassembly alone.
      continue;
    }

    bool binary = (flags & CURLWS_BINARY) != 0;
    bool text = (flags & CURLWS_TEXT) != 0;
    if (binary == text) {
      errno = EPROTO;
      return -1;
    }

    if (!rx->active) {
      rx->active = true;
      rx->binary = binary;
    } else if (rx->binary != binary) {
      errno = EPROTO;
      return -1;
    }

    if (received > sizeof(rx->data) - rx->length) {
      LOG_ERR("WebSocket message exceeds the tunnel frame limit");
      errno = EMSGSIZE;
      return -1;
    }
    if (received != 0) {
      memcpy(rx->data + rx->length, chunk, received);
      rx->length += received;
    }

    // bytesleft describes the remainder of this WebSocket frame. CURLWS_CONT
    // tells us whether another frame belongs to this same WebSocket message.
    if (meta->bytesleft != 0 || (flags & CURLWS_CONT))
      continue;

    if (rx->binary &&
        handle_ws_message(streams, count, rx->data, rx->length) < 0) {
      LOG_ERRNO("invalid WebSocket tunnel frame", errno);
      return -1;
    }

    rx->length = 0;
    rx->active = false;
    rx->binary = false;
  }
}

static int flush_tcp_queue(struct tunnel_stream *stream) {
  while (stream->to_tcp_head != NULL) {
    struct tcp_chunk *chunk = stream->to_tcp_head;
    ssize_t written = send(stream->fd, chunk->data + chunk->offset,
                           chunk->length - chunk->offset, MSG_NOSIGNAL);
    if (written < 0) {
      if (errno == EINTR)
        continue;
      if (errno == EAGAIN || errno == EWOULDBLOCK)
        return 0;
      return -1;
    }
    if (written == 0) {
      errno = EPIPE;
      return -1;
    }

    chunk->offset += (size_t)written;
    stream->to_tcp_bytes -= (size_t)written;
    if (chunk->offset == chunk->length) {
      stream->to_tcp_head = chunk->next;
      if (stream->to_tcp_head == NULL)
        stream->to_tcp_tail = NULL;
      free(chunk);
    }
  }

  // Apply the remote FIN only after all preceding DATA frames have reached
  // the local TCP socket.
  if (stream->remote_fin_received && !stream->remote_fin_applied) {
    if (shutdown(stream->fd, SHUT_WR) < 0 && errno != ENOTCONN)
      return -1;
    stream->remote_fin_applied = true;
  }
  return 0;
}

static int read_tcp_data(struct tunnel_stream *stream) {
  unsigned char buffer[TCP_BUFFER_SIZE];
  for (;;) {
    if (stream->local_fin_sent)
      return 0;

    // Leave room for one full packet before reading. This pauses the local
    // TCP side under WebSocket backpressure instead of overflowing its queue.
    if (ws_pending_bytes >
        MAX_PENDING_WEBSOCKET - (TCP_BUFFER_SIZE + 5))
      return 0;

    ssize_t received = recv(stream->fd, buffer, sizeof(buffer), 0);
    if (received > 0) {
      if (queue_ws_frame(DUMB_WS_FRAME_DATA, stream->id, buffer,
                         (size_t)received) < 0)
        return -1;
      continue;
    }
    if (received == 0) {
      if (queue_ws_frame(DUMB_WS_FRAME_FIN, stream->id, NULL, 0) < 0)
        return -1;
      stream->local_fin_sent = true;
      return 0;
    }
    if (errno == EINTR)
      continue;
    if (errno == EAGAIN || errno == EWOULDBLOCK)
      return 0;
    return -1;
  }
}

static int tunnel_event_loop(CURL *curl) {
  struct tunnel_stream streams[MAX_STREAMS] = {0};
  size_t stream_count = 0;
  struct ws_rx_buffer ws_rx = {0};
  curl_socket_t ws_socket = CURL_SOCKET_BAD;

  CURLcode rc = curl_easy_getinfo(curl, CURLINFO_ACTIVESOCKET, &ws_socket);
  if (rc != CURLE_OK || ws_socket == CURL_SOCKET_BAD) {
    errno = ENOTCONN;
    return -1;
  }

  for (;;) {
    if (receive_ws_messages(curl, streams, &stream_count, &ws_rx) < 0)
      break;
    if (flush_ws_queue(curl) < 0)
      break;

    struct pollfd poll_fds[MAX_STREAMS + 1];
    memset(poll_fds, 0, sizeof(poll_fds));
    poll_fds[0].fd = (int)ws_socket;
    poll_fds[0].events = POLLIN | (ws_head != NULL ? POLLOUT : 0);

    for (size_t i = 0; i < stream_count; i++) {
      poll_fds[i + 1].fd = streams[i].fd;
      if (!streams[i].local_fin_sent &&
          ws_pending_bytes <=
              MAX_PENDING_WEBSOCKET - (TCP_BUFFER_SIZE + 5))
        poll_fds[i + 1].events |= POLLIN | POLLRDHUP;
      if (streams[i].to_tcp_head != NULL)
        poll_fds[i + 1].events |= POLLOUT;
    }

    int ready;
    do {
      ready = poll(poll_fds, stream_count + 1, 1000);
    } while (ready < 0 && errno == EINTR);
    if (ready < 0)
      break;

    if (poll_fds[0].revents & (POLLERR | POLLHUP | POLLNVAL)) {
      errno = ECONNRESET;
      break;
    }

    // The poll array is a snapshot. Process TCP descriptors before reading
    // WebSocket frames, which may add or remove streams.
    for (size_t i = stream_count; i > 0; i--) {
      short events = poll_fds[i].revents;
      if (events == 0)
        continue;

      int fd = poll_fds[i].fd;
      int index = find_stream_by_fd(streams, stream_count, fd);
      if (index < 0)
        continue;

      if ((events & POLLOUT) &&
          flush_tcp_queue(&streams[index]) < 0) {
        queue_ws_frame(DUMB_WS_FRAME_CLOSE, streams[index].id, NULL, 0);
        remove_stream(streams, &stream_count, (size_t)index);
        continue;
      }

      index = find_stream_by_fd(streams, stream_count, fd);
      if (index < 0)
        continue;

      if (events & (POLLIN | POLLHUP | POLLRDHUP)) {
        if (streams[index].local_fin_sent) {
          // Stop watching RDHUP after the read half has closed. A full HUP
          // still means the socket cannot make further progress.
          if (events & POLLHUP) {
            queue_ws_frame(DUMB_WS_FRAME_CLOSE, streams[index].id, NULL, 0);
            remove_stream(streams, &stream_count, (size_t)index);
          }
          continue;
        }

        if (ws_pending_bytes >
            MAX_PENDING_WEBSOCKET - (TCP_BUFFER_SIZE + 5)) {
          if (events & POLLHUP) {
            queue_ws_frame(DUMB_WS_FRAME_CLOSE, streams[index].id, NULL, 0);
            remove_stream(streams, &stream_count, (size_t)index);
          }
          continue;
        }
        if (read_tcp_data(&streams[index]) < 0) {
          queue_ws_frame(DUMB_WS_FRAME_CLOSE, streams[index].id, NULL, 0);
          remove_stream(streams, &stream_count, (size_t)index);
          continue;
        }
      }

      index = find_stream_by_fd(streams, stream_count, fd);
      if (index >= 0 && (events & (POLLERR | POLLNVAL))) {
        queue_ws_frame(DUMB_WS_FRAME_CLOSE, streams[index].id, NULL, 0);
        remove_stream(streams, &stream_count, (size_t)index);
      }
    }

    if (poll_fds[0].revents & POLLIN) {
      if (receive_ws_messages(curl, streams, &stream_count, &ws_rx) < 0)
        break;
    }
    if (poll_fds[0].revents & POLLOUT) {
      if (flush_ws_queue(curl) < 0)
        break;
    }
  }

  clear_streams(streams, &stream_count);
  clear_ws_queue();
  return -1;
}

int websocket_connect(const char *url) {
  if (url == NULL || url[0] == '\0') {
    errno = EINVAL;
    return -1;
  }

  CURL *curl = curl_easy_init();
  if (curl == NULL) {
    errno = ENOMEM;
    return -1;
  }

  CURLcode rc;
#define SET_WSOPT(option, value)                                               \
  do {                                                                         \
    rc = curl_easy_setopt(curl, option, value);                                \
    if (rc != CURLE_OK) {                                                      \
      LOG_ERR("curl_easy_setopt(%s) failed: %s", #option,                     \
              curl_easy_strerror(rc));                                        \
      errno = EINVAL;                                                          \
      goto cleanup;                                                            \
    }                                                                          \
  } while (0)

  SET_WSOPT(CURLOPT_URL, url);
  SET_WSOPT(CURLOPT_CONNECT_ONLY, 2L);
  SET_WSOPT(CURLOPT_CONNECTTIMEOUT_MS, 10000L);
  SET_WSOPT(CURLOPT_NOSIGNAL, 1L);
  SET_WSOPT(CURLOPT_TCP_KEEPALIVE, 1L);
  SET_WSOPT(CURLOPT_TCP_KEEPIDLE, 30L);
  SET_WSOPT(CURLOPT_TCP_KEEPINTVL, 10L);
  SET_WSOPT(CURLOPT_TCP_KEEPCNT, 3L);
  SET_WSOPT(CURLOPT_SSL_VERIFYPEER, 1L);
  SET_WSOPT(CURLOPT_SSL_VERIFYHOST, 2L);

  LOG("connecting WebSocket tunnel");
  rc = curl_easy_perform(curl);
  if (rc != CURLE_OK) {
    LOG_WARN("WebSocket connection failed: %s", curl_easy_strerror(rc));
    errno = ECONNREFUSED;
    goto cleanup;
  }

  LOG("WebSocket tunnel connected");
  errno = 0;
  (void)tunnel_event_loop(curl);
  LOG_WARN("WebSocket tunnel disconnected");

cleanup:
  {
    int saved_errno = errno;
    curl_easy_cleanup(curl);
    errno = saved_errno;
  }
#undef SET_WSOPT
  // Return success once the upgrade completed. The caller uses this to
  // distinguish an established session ending from a failed handshake.
  return rc == CURLE_OK ? 0 : -1;
}
