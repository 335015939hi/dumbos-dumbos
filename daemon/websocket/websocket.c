
#include <errno.h>
#include <unistd.h>

#include "../../common.h"
#include "../daemon.h"
#include "websocket.h"

int websocket_main(const struct daemon_opts *) {
  pid_t pid = fork();
  if (pid < 0) {
    return errno;
  }

  if (pid != 0) {
    return 0; // parent
  }

  for (;;) {
    // open the connection, foward port
    sleep(300);
  }
}
