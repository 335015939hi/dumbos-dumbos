
#include <errno.h>
#include <stdlib.h>
#include <unistd.h>

#include "../../common.h"
#include "../../requestid.h"
#include "../daemon.h"
#include "../util.h"
#include "websocket.h"

int websocket_main(const struct daemon_opts *options) {
  pid_t pid = fork();
  if (pid < 0) {
    return errno;
  }

  if (pid != 0) {
    return 0; // parent
  }

  struct DUMBOS_USER_DATA *userdata = dumbos_alloc_get_user();
  if (userdata == NULL) {
    LOG_ERRNO("dumbos_alloc_get_user() failed", errno);
    return errno;
  }
  char *username = NULL;
  if (0 > asprintf(&username, "%s", userdata->username)) {
    LOG_ERRNO("asprintf() failed", errno);
    free(userdata);
    return errno;
  }
  free(userdata);
  const char *requestid;
  char *request_signature = malloc(ED25519_SIGNATURE_HEX_SIZE);
  if (request_signature == NULL) {
    LOG_ERRNO("failed to malloc for request_signature", errno);
    return errno;
  }

  char *url;
  long long net_time;

  for (;;) {
    sleep(300);

    requestid = request_id_generate();
    if (requestid == NULL) {
      LOG_ERRNO("failed to generate requestid", errno);
      continue;
    }

    net_time = get_network_time();
    if (net_time < 0) {
      LOG_WARN("websocket tunnel connection: failed to get time from network");
      continue;
    }

    url = alloc_construct_request_URL(DUMB_WEBSOCKET_TUNNEL_SERVER, username,
                                      requestid, request_signature, net_time,
                                      "dummy");
    // TODO: open the connection, foward port
    websocket_connect(url);
    free(url);
  }
}
