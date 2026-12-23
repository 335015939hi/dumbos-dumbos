
#define _GNU_SOURCE

#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mount.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#include "../common.h"
#include "../exec_wrapper.h"
#include "command.h"
#include "daemon.h"
#include "util.h"

// commmand handlers.
// return a malloc'ed string for info. put return status into *ret_val.
#ifdef DEBUG_MODE
int payload_cmd_shell(void *script, size_t script_size, int sockfd) {
  int err;
  if (script_size == 0) {
    LOG("empty script. exiting");
    return 0;
  }
  // sanity check:force NULL terminate
  ((char *)script)[script_size - 1] = '\0';
  LOG("starting");
  LOG("running '%s'", (char *)script);
  err = system(script);
  if (err < 0) {
    err = errno;
    LOG_ERRNO("failed to execute system()", err);
    write_string(sockfd, "internal error:system()");
    return err;
  }
  if (WIFEXITED(err)) {
    err = WEXITSTATUS(err);
    LOG("script exited with %d:%s", err, strerror(err));
    return err;
  } else {
    LOG_ERR("script exited with unknown error:%d", err);
    write_string(sockfd, "internal error");
    return err;
  }
}

#endif // DEBUG_MODE
int payload_cmd_install_this(void *apk, size_t apk_size, int sockfd) {
  LOG_DEBUG("starting");
  int err;
  int fd;

  LOG_DEBUG("apk_size=%ld", apk_size);
  char *path = malloc(PATH_MAX);
  if (path == NULL) {
    err = errno;
    LOG_ERRNO("failed to alloc", err);
    write_string(sockfd, "Out of memory");
    return err;
  }

  err = snprintf(path, PATH_MAX, "%s%s", get_tmpdir(), "tmp.apk");
  if (err < 0) {
    err = errno;
    LOG_ERRNO("snprintf() failed", err);
    free(path);
    write_string(sockfd, "Internal error");
    return err;
  } else if (err >= PATH_MAX) {
    LOG_ERR("path too long");
    free(path);
    write_string(sockfd, "filename too long");
    return ENAMETOOLONG;
  }
  LOG_DEBUG("writing payload to %s", path);

  fd = open(path, O_CREAT | O_WRONLY | O_TRUNC, 0644);
  if (fd < 0) {
    err = errno;
    LOG_ERRNO("open() failed", err);
    free(path);
    write_string(sockfd, "internal error");
    return err;
  }
  LOG_DEBUG("fd=%d", fd);

  err = write_all(fd, apk, apk_size);
  if (err < 0) {
    err = errno;
    LOG_ERRNO("write_all() failed", err);
    close(fd);
    unlink(path);
    free(path);
    write_string(sockfd, "internal Error");
    return err;
  }
  close(fd);

  LOG_DEBUG("execv_wrapper() /system/bin/pm install %s", path);
  err = execv_wrapper("/system/bin/pm",
                      (char *const[]){"/system/bin/pm", "install", path, NULL});
  LOG_DEBUG("execv_wrapper() exited with %d", err);
  unlink(path);
  free(path);
  if (err < 0) {
    LOG_ERRNO("execv_wrapper() failed", errno);
    write_string(sockfd, "internal error");
    return errno;
  } else if (err != 0) {
    write_string(sockfd, "internal error");
    LOG_ERRNO("command failed", err);
    return err;
  } else {
    write_string(sockfd, "done");
    return 0;
  }
}

int payload_cmd_install_path(const char *strings, size_t size, int sockfd) {
  return ENOSYS;
}
int payload_cmd_set_adb_enabled(bool enabled) {
  LOG("%s adb", enabled ? "enabling" : "disabling");
  return set_adb_enabled(enabled);
}
int payload_cmd_set_wifi_enabled(bool enabled) {
  LOG("%s wifi", enabled ? "enabling" : "disabling");
  return set_wifi_enabled(enabled);
}
int payload_cmd_set_oem_unlock_enabled(bool enabled) {
  LOG("%s OEM unlock", enabled ? "enabling" : "disabling");
  return set_oem_lock(!enabled);
}
int payload_cmd_composite(void *data, size_t size, time_t time, int sockfd) {
  if (size < sizeof(uint16_t)) {
    LOG_ERR("composite payload: invalid size detected");
    write_string(sockfd, "invalid");
    return EINVAL;
  }
  uint16_t data_temp;
  memcpy(&data_temp, data, sizeof(data_temp));
  uint16_t payload_count = ntohs(data_temp);
  LOG("composite payload: counted %hd payloads", payload_count);
  size_t offset = sizeof(uint16_t);
  for (int i = 0; i < payload_count; i++) {
    LOG_DEBUG("processing payload %d", i);
    uint32_t payload_size;
    if (offset + sizeof(uint32_t) > size) {
      LOG_ERR("composite payload: invalid size detected");
      write_string(sockfd, "invalid");
      return EINVAL;
    }
    uint32_t data_temp_2;
    memcpy(&data_temp_2, ((char *)data) + offset, sizeof(data_temp_2));
    payload_size = ntohl(data_temp_2);
    offset += sizeof(uint32_t);
    LOG_DEBUG("detected payload size %lu", (unsigned long)payload_size);
    if (offset + payload_size > size) {
      LOG_ERR("composite payload: invalid size detected");
      write_string(sockfd, "invalid");
      return EINVAL;
    }
    LOG_DEBUG("handling payload %d", i);
    if (payload_size < sizeof(struct DUMB_PAYLOAD)) {
      LOG_ERR("composite payload %d: size %u too small", i, payload_size);
      write_string(sockfd, "invalid");
      return EINVAL;
    }
    int err = handle_one_payload(
        sockfd, (struct DUMB_PAYLOAD *)(((char *)data) + offset), time,
        payload_size - sizeof(struct DUMB_PAYLOAD));
    LOG_DEBUG("handle_one_payload() exited with %d", err);
    if (err != 0) {
      LOG_ERRNO("handle_one_payload() failed", err);
      write_string(sockfd, "something went wrong");
      return err;
    }
    offset += payload_size;
  }
  return 0;
}

const char *const sdcard_export_source = "/sdcard/";
const char *const sdcard_import_dest = "/sdcard/import-%lld";
const char *const external_mountpoint = "/tmp/";
const char *const external_export_dest = "%sexport-%lld";
const char *const external_import_source = external_mountpoint;
const char *const external_fstype = "exfat";

static int try_mount_copy(const char *devname, const char *mountpoint,
                          const char *fstype, unsigned long flags,
                          const char *mount_data, const char *copy_src,
                          const char *copy_dst, int sockfd) {
  char path[PATH_MAX];
  int err;
  snprintf(path, sizeof(path), "/dev/block/%s1", devname);
  LOG("trying %s", path);
  err = mount_copy_unmount_ns(path, mountpoint, fstype, flags, mount_data,
                              copy_src, copy_dst, sockfd);
  if (err == 0)
    return 0;
  snprintf(path, sizeof(path), "/dev/block/%sp1", devname);
  LOG("trying %s", path);
  err = mount_copy_unmount_ns(path, mountpoint, fstype, flags, mount_data,
                              copy_src, copy_dst, sockfd);
  if (err == 0)
    return 0;
  snprintf(path, sizeof(path), "/dev/block/%s", devname);
  LOG("trying %s", path);
  return mount_copy_unmount_ns(path, mountpoint, fstype, flags, mount_data,
                               copy_src, copy_dst, sockfd);
}

int payload_cmd_files_import(int sockfd) {
  char *import_path;
  int err;
  if (asprintf(&import_path, sdcard_import_dest, (long long)time(NULL)) < 0) {
    err = errno;
    LOG_ERRNO("asprintf failed", err);
    write_string(sockfd, "internal error");
    return err;
  }
  LOG("importing files from external drive to '%s'", import_path);
  char *devname = find_removable_blockdev();
  if (devname == NULL) {
    err = errno;
    write_string(sockfd, "no removable drive found");
    free(import_path);
    return err;
  }
  err = try_mount_copy(devname, external_mountpoint, external_fstype,
                       MS_NODEV | MS_NOSUID | MS_NOEXEC, NULL,
                       external_import_source, import_path, sockfd);
  free(devname);
  free(import_path);
  if (err != 0) {
    err = errno;
    LOG_ERRNO("copy failed", err);
    write_string(sockfd, "copying failed");
    write_string(sockfd, strerror(err));
    return err;
  }
  write_string(sockfd, "done");
  return 0;
}
int payload_cmd_files_export(int sockfd) {
  char *export_path;
  int err;
  if (asprintf(&export_path, external_export_dest, external_mountpoint,
               (long long)time(NULL)) < 0) {
    err = errno;
    LOG_ERRNO("asprintf failed", errno);
    write_string(sockfd, "internal error");
    return err;
  }
  LOG("exporting files to '%s'", export_path);
  char *devname = find_removable_blockdev();
  if (devname == NULL) {
    err = errno;
    write_string(sockfd, "no removable drive found");
    free(export_path);
    return err;
  }
  err = try_mount_copy(devname, external_mountpoint, external_fstype,
                       MS_NODEV | MS_NOSUID | MS_NOEXEC,
                       "fmask=00117,dmask=00007,uid=0,gid=0",
                       sdcard_export_source, export_path, sockfd);
  free(devname);
  free(export_path);
  if (err != 0) {
    err = errno;
    LOG_ERRNO("copy failed", err);
    write_string(sockfd, "copying failed");
    write_string(sockfd, strerror(err));
    if (err == ENOENT) {
      char *msg;
      if (0 >
          asprintf(
              &msg,
              "make sure '%s' exists! that should be the location of all the "
              "files "
              "to export (or possibly your USB is unplugged or not detected)",
              sdcard_export_source)) {
        err = errno;
        write_string(sockfd, "internal error");
        LOG_ERRNO("asprintf fail", err);
        return err;
      }
      write_string(sockfd, msg);
      free(msg);
    }
    return err;
  }
  write_string(sockfd, "done");
  return 0;
}

int payload_cmd_singbox_add(int sockfd, char *data, size_t size) {
  LOG_DEBUG("starting");
  const char *filename = data;
  size_t fname_len = strnlen(filename, size);
  if (fname_len >= size) {
    LOG_ERROR("invalid sing box filename detected");
    return EINVAL;
  }
  size_t config_size = size - fname_len - 1;
  if (config_size <
      2) { // should probably be at least 2 bytes for a valid config
    LOG_ERROR("invalid sing box config size detected");
    return EINVAL;
  }
  if (!check_allowed_chars(filename,
                           SINGBOX_CONFIG_FILENAME_ALLOWED_CHARACTERS)) {
    LOG_ERROR("invalid characters detected in singbox config filename '%s'",
              filename);
    return EINVAL;
  }

  const char *config_data = data + fname_len + 1;
  char *config_path = NULL;
  char *tmp_path = NULL;
  FILE *config_file = NULL;
  int fd = -1;
  int err = 0;

  if (asprintf(&config_path, "%s/%s", SING_BOX_CONFIGDIR, filename) < 0) {
    LOG_ERRNO("asprintf failed", errno);
    return errno;
  }
  if (asprintf(&tmp_path, "%s.tmp.XXXXXX", config_path) < 0) {
    err = errno;
    LOG_ERRNO("failed to allocate temporary config path", err);
    free(config_path);
    return err;
  }

  fd = mkstemp(tmp_path);
  if (fd < 0) {
    err = errno;
    LOG_ERRNO("failed to create temporary config file", err);
    goto fail;
  }
  config_file = fdopen(fd, "wb");
  if (config_file == NULL) {
    err = errno;
    LOG_ERRNO("failed to open temporary config stream", err);
    close(fd);
    fd = -1;
    goto fail;
  }
  fd = -1; // the FILE stream now owns the descriptor

  errno = 0;
  if (config_size != fwrite(config_data, 1, config_size, config_file)) {
    err = errno ? errno : EIO;
    LOG_ERROR("failed writing temporary config for '%s'", config_path);
    LOG_ERRNO("failed writing config data", err);
    goto fail;
  }

  if (fclose(config_file) != 0) {
    config_file = NULL;
    err = errno ? errno : EIO;
    LOG_ERROR("failed closing temporary config for '%s'", config_path);
    LOG_ERRNO("fclose() failed", err);
    goto fail;
  }
  config_file = NULL;

  if (rename(tmp_path, config_path) != 0) {
    err = errno;
    LOG_ERRNO("failed to replace sing-box config", err);
    goto fail;
  }

  free(tmp_path);
  free(config_path);
  return 0;

fail:
  if (config_file != NULL) {
    if (fclose(config_file) != 0) {
      LOG_ERRNO("fclose() failed during cleanup", errno);
    }
  } else if (fd >= 0) {
    close(fd);
  }
  if (tmp_path != NULL && unlink(tmp_path) != 0 && errno != ENOENT) {
    LOG_ERRNO("failed to remove temporary config file", errno);
  }
  free(tmp_path);
  free(config_path);
  return err ? err : EIO;
}
int payload_cmd_singbox_del(int sockfd, char *data, size_t size) {
  LOG_DEBUG("starting");
  if (data[size - 1] != '\0') {
    LOG_ERROR("malformed data");
    return EINVAL;
  }
  if (!check_allowed_chars(data, SINGBOX_CONFIG_FILENAME_ALLOWED_CHARACTERS)) {
    LOG_ERROR("invalid characters detected in singbox config filename '%s'",
              data);
    return EINVAL;
  }

  char *config_path = NULL;
  if (0 > asprintf(&config_path, "%s/%s", SING_BOX_CONFIGDIR, data)) {
    LOG_ERRNO("asprintf failed", errno);
    return errno;
  }

  int err = unlink(config_path);
  if (err != 0) {
    if (errno != ENOENT) { // do not treat file not found as error
      LOG_ERRNO("unlink failed", errno);
      free(config_path);
      return errno;
    } else {
      LOG_WARN("file '%s' not found", config_path);
    }
  }
  free(config_path);
  return 0;
}
