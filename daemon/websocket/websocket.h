#ifndef _DAEMON_WEBSOCKET_WEBSOCKET_H
#define _DAEMON_WEBSOCKET_WEBSOCKET_H

#include "../../common.h"
#include "../daemon.h"

#ifdef DEBUG_MODE
#define DUMB_WEBSOCKET_TUNNEL_SERVER "ws://10.0.2.2:8080/tunnel"
#else
#define DUMB_WEBSOCKET_TUNNEL_SERVER "wss://91-226-221-47.sslip.io:4738/tunnel"
#endif

// foward this local port to the server
#define DUMB_WEBSOCKET_TUNNEL_FORWARDED_PORT 3350

// Binary WebSocket tunnel frame types. Each frame is:
// type (1 byte), stream ID (4-byte big-endian), payload.
#define DUMB_WS_FRAME_OPEN 1
#define DUMB_WS_FRAME_DATA 2
#define DUMB_WS_FRAME_CLOSE 3
#define DUMB_WS_FRAME_OPEN_OK 4
#define DUMB_WS_FRAME_OPEN_ERR 5
#define DUMB_WS_FRAME_FIN 6

int websocket_main(const struct daemon_opts *, int server_socket_fd);
int websocket_connect(const char *url);

#endif
