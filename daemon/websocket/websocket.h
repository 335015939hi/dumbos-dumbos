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

int websocket_main(const struct daemon_opts *);
void websocket_connect(const char *url);

#endif
