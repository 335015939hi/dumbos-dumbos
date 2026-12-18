#include <curl/curl.h>

#include <errno.h>
#include <stdlib.h>
#include <unistd.h>

#include "../../common.h"
#include "../../requestid.h"
#include "../util.h"
#include "websocket.h"

int websocket_main(const struct daemon_opts *options, int server_socket_fd) {
  (void)options;

  pid_t pid = fork();
  if (pid < 0)
    return errno;
  if (pid != 0)
    return 0;

  // Do not keep the daemon's IPC listener alive if the main daemon exits.
  if (server_socket_fd >= 0)
    close(server_socket_fd);

  // This process owns the persistent outbound tunnel.
  if (curl_global_init(CURL_GLOBAL_DEFAULT) != CURLE_OK) {
    LOG_ERR("curl_global_init() failed");
    _exit(1);
  }

  unsigned int backoff = 5;
  for (;;) {
    struct DUMBOS_USER_DATA *userdata = dumbos_alloc_get_user();
    if (userdata == NULL) {
      LOG_ERRNO("dumbos_alloc_get_user() failed", errno);
      sleep(backoff);
      if (backoff < 300)
        backoff = backoff > 150 ? 300 : backoff * 2;
      continue;
    }

    const char *requestid = request_id_generate();
    if (requestid == NULL) {
      LOG_ERRNO("request_id_generate() failed", errno);
      free(userdata);
      sleep(backoff);
      if (backoff < 300)
        backoff = backoff > 150 ? 300 : backoff * 2;
      continue;
    }

    long long net_time = get_network_time();
    if (net_time < 0) {
      LOG_WARN("WebSocket tunnel: failed to get network time");
      free(userdata);
      sleep(backoff);
      if (backoff < 300)
        backoff = backoff > 150 ? 300 : backoff * 2;
      continue;
    }

    char request_signature[ED25519_SIGNATURE_HEX_SIZE];
    int err = request_id_sign(request_signature, userdata->username, requestid,
                              net_time, userdata->priv_key_hex);
    if (err != 0) {
      LOG_ERRNO("request_id_sign() failed", err);
      free(userdata);
      sleep(backoff);
      if (backoff < 300)
        backoff = backoff > 150 ? 300 : backoff * 2;
      continue;
    }

    char *url = alloc_construct_request_URL(
        DUMB_WEBSOCKET_TUNNEL_SERVER, userdata->username, requestid,
        request_signature, net_time, "dummy");
    free(userdata);

    if (url == NULL) {
      LOG_ERRNO("alloc_construct_request_URL() failed", errno);
      sleep(backoff);
      if (backoff < 300)
        backoff = backoff > 150 ? 300 : backoff * 2;
      continue;
    }

    int connect_result = websocket_connect(url);
    int connect_errno = errno;
    free(url);

    if (connect_result == 0) {
      backoff = 5;
    } else {
      LOG_WARN_ERRNO("WebSocket tunnel disconnected", connect_errno);
      if (backoff < 300)
        backoff = backoff > 150 ? 300 : backoff * 2;
    }

    sleep(backoff);
  }
}
