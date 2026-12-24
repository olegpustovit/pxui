/* The XDG desktop portal's D-Bus: a thin libdbus-1 layer, connections and messages with an iterator stack inside,
 * so Rust never lays out DBusMessageIter. pxui_atspi's shim (src/shim.c there) with a pd_ prefix, so both link into
 * one binary; the portal protocol lives in Rust (src/portal.rs). Strings come from Rust as (pointer, length). */
#include <dbus/dbus.h>
#include <errno.h>
#include <poll.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/inotify.h>
#include <time.h>
#include <unistd.h>

#define PD_DEPTH 16
/* A bus that takes no more than this long to read what we say is alive. */
#define PD_WRITE_MS 5000

static int64_t now_ms(void) {
  struct timespec t;
  clock_gettime(CLOCK_MONOTONIC, &t);
  return (int64_t)t.tv_sec * 1000 + t.tv_nsec / 1000000;
}

/* The time `ms` from now, never early: now_ms drops the fraction of its millisecond. */
static int64_t after_ms(int ms) { return now_ms() + ms + 1; }

/* Write all that is queued, by `end`; 0 when the bus did not take it. dbus_connection_flush, and every libdbus call that
 * waits, first waits without any limit for this, and for good on a bus that accepts and then says nothing. */
static int drain(DBusConnection *c, int64_t end) {
  while (dbus_connection_has_messages_to_send(c)) {
    int64_t left = end - now_ms();
    if (left <= 0 || !dbus_connection_read_write(c, (int)left)) return 0;
  }
  return 1;
}

typedef struct {
  DBusMessage *m;
  DBusMessageIter it[PD_DEPTH];
  int depth; /* index of the current iterator */
  int failed; /* a write failed (out of memory or invalid data): the message is not sent */
  char *buf;
  size_t cap;
} pd_msg;

static void copy_error(DBusError *e, char *out, size_t len) {
  if (len) {
    strncpy(out, e->message ? e->message : (e->name ? e->name : "D-Bus error"), len - 1);
    out[len - 1] = 0;
  }
  dbus_error_free(e);
}

static pd_msg *wrap(DBusMessage *m, int reading) {
  if (!m) return NULL;
  pd_msg *x = calloc(1, sizeof *x);
  if (!x) { dbus_message_unref(m); return NULL; }
  x->m = m;
  if (reading) dbus_message_iter_init(m, &x->it[0]);
  else dbus_message_iter_init_append(m, &x->it[0]);
  return x;
}

/* Say Hello and copy the unique name the bus gives. Not dbus_bus_register: it holds a lock of the whole process while it
 * waits, so one bus that does not answer would stop every other user of libdbus. */
static int hello(DBusConnection *c, int64_t end, char *name, size_t namelen, DBusError *e) {
  DBusMessage *call = dbus_message_new_method_call(DBUS_SERVICE_DBUS, DBUS_PATH_DBUS, DBUS_INTERFACE_DBUS, "Hello");
  dbus_uint32_t serial = 0;
  int sent = call && dbus_connection_send(c, call, &serial);
  if (call) dbus_message_unref(call);
  if (!sent) { dbus_set_error_const(e, DBUS_ERROR_NO_MEMORY, "out of memory"); return 0; }
  int open = drain(c, end);
  for (;;) {
    DBusMessage *m;
    while ((m = dbus_connection_pop_message(c))) {
      if (dbus_message_get_reply_serial(m) != serial) { dbus_message_unref(m); continue; }
      const char *given = NULL;
      int ok = !dbus_set_error_from_message(e, m) && dbus_message_get_args(m, e, DBUS_TYPE_STRING, &given, DBUS_TYPE_INVALID);
      if (ok) { strncpy(name, given, namelen - 1); name[namelen - 1] = 0; }
      dbus_message_unref(m);
      return ok;
    }
    int64_t left = end - now_ms();
    if (!open || left <= 0) break;
    open = dbus_connection_read_write(c, (int)left);
  }
  dbus_set_error_const(e, DBUS_ERROR_NO_REPLY, dbus_connection_get_is_connected(c) ? "the bus does not answer" : "the bus closed the connection");
  return 0;
}

DBusConnection *pd_open(const char *address, int timeout_ms, char *name, size_t namelen, char *err, size_t errlen) {
  if (!dbus_threads_init_default()) return NULL;
  int64_t end = after_ms(timeout_ms);
  DBusError e;
  dbus_error_init(&e);
  DBusConnection *c = dbus_connection_open_private(address, &e);
  if (c) dbus_connection_set_exit_on_disconnect(c, FALSE);
  if (c && !hello(c, end, name, namelen, &e)) {
    dbus_connection_close(c);
    dbus_connection_unref(c);
    c = NULL;
  }
  if (!c) copy_error(&e, err, errlen);
  return c;
}

/* libdbus reads the addresses of the buses once, for all of the process. Let it keep one for the system bus that nobody
 * listens at, and put the environment back, which programs we start still get. Before any thread. */
void pd_no_system_bus(void) {
  const char *name = "DBUS_SYSTEM_BUS_ADDRESS", *set = getenv(name);
  char *was = set ? strdup(set) : NULL;
  if ((set && !was) || !dbus_threads_init_default()) { free(was); return; }
  if (!setenv(name, "unix:path=/dev/null", 1)) {
    DBusConnection *c = dbus_bus_get_private(DBUS_BUS_SYSTEM, NULL);
    if (c) { dbus_connection_close(c); dbus_connection_unref(c); }
    if (was) setenv(name, was, 1);
    else unsetenv(name);
  }
  free(was);
}

void pd_close(DBusConnection *c) {
  dbus_connection_close(c);
  dbus_connection_unref(c);
}

int pd_fd(DBusConnection *c) {
  int fd = -1;
  return dbus_connection_get_unix_fd(c, &fd) ? fd : -1;
}

/* Sleep until the bus is readable or the monitor's owner closes its stop socket. */
int pd_wait_settings(int bus, int stop) {
  struct pollfd fds[] = {{.fd = bus, .events = POLLIN}, {.fd = stop, .events = POLLIN}};
  int ready;
  do { ready = poll(fds, 2, -1); } while (ready < 0 && errno == EINTR);
  return ready > 0 && !fds[1].revents && fds[0].revents;
}

/* A descriptor that is readable when something in the folder got a new name or new rights, or -1. */
int pd_watch_folder(const char *path) {
  int fd = inotify_init1(IN_CLOEXEC | IN_NONBLOCK);
  if (fd >= 0 && inotify_add_watch(fd, path, IN_CREATE | IN_MOVED_TO | IN_ATTRIB | IN_ONLYDIR) < 0) { close(fd); fd = -1; }
  return fd;
}

/* Sleep until the bus or `wake` is readable: 1 when `wake` is, 2 when neither was within timeout_ms (-1: no limit). */
int pd_wait_either(int bus, int wake, int timeout_ms) {
  struct pollfd fds[] = {{.fd = bus, .events = POLLIN}, {.fd = wake, .events = POLLIN}};
  int ready;
  do { ready = poll(fds, 2, timeout_ms); } while (ready < 0 && errno == EINTR);
  return ready == 0 ? 2 : ready < 0 || fds[1].revents;
}

int pd_add_match(DBusConnection *c, const char *rule, char *err, size_t errlen) {
  DBusError e;
  dbus_error_init(&e);
  if (!drain(c, after_ms(PD_WRITE_MS))) { strncpy(err, "the bus does not answer", errlen); return 0; }
  dbus_bus_add_match(c, rule, &e);
  if (dbus_error_is_set(&e)) { copy_error(&e, err, errlen); return 0; }
  return 1;
}

pd_msg *pd_new_call(const char *dest, const char *path, const char *iface, const char *member) {
  return wrap(dbus_message_new_method_call(dest, path, iface, member), 0);
}
pd_msg *pd_new_signal(const char *path, const char *iface, const char *member) {
  return wrap(dbus_message_new_signal(path, iface, member), 0);
}
pd_msg *pd_new_reply(pd_msg *call) { return wrap(dbus_message_new_method_return(call->m), 0); }
pd_msg *pd_new_error(pd_msg *call, const char *name, const char *text) { return wrap(dbus_message_new_error(call->m, name, text), 0); }
/* Only the bus name `name` receives the signal. */
void pd_address_to(pd_msg *x, const char *name) {
  if (!dbus_validate_bus_name(name, NULL) || !dbus_message_set_destination(x->m, name)) x->failed = 1;
}
/* A call or a signal at any other path ends the process: libdbus asserts it. */
int pd_valid_path(const char *path) { return dbus_validate_path(path, NULL); }
int pd_no_reply(pd_msg *x) { return dbus_message_get_no_reply(x->m); }
/* Stop reading the bus while messages of this many bytes wait here. */
void pd_limit(DBusConnection *c, int64_t bytes) { dbus_connection_set_max_received_size(c, (long)bytes); }

void pd_free(pd_msg *x) {
  if (!x) return;
  dbus_message_unref(x->m);
  free(x->buf);
  free(x);
}

/* A basic value; strings, object paths and signatures as (p, len). */
void pd_put(pd_msg *x, int type, const void *p, size_t len) {
  if (x->failed) return;
  if (type == DBUS_TYPE_STRING || type == DBUS_TYPE_OBJECT_PATH || type == DBUS_TYPE_SIGNATURE) {
    if (len + 1 > x->cap) {
      char *b = realloc(x->buf, len + 1);
      if (!b) { x->failed = 1; return; }
      x->buf = b;
      x->cap = len + 1;
    }
    memcpy(x->buf, p, len);
    x->buf[len] = 0;
    /* a NUL inside the text ends it; invalid UTF-8 or paths are refused below instead of aborting */
    if (type == DBUS_TYPE_STRING && !dbus_validate_utf8(x->buf, NULL)) { x->failed = 1; return; }
    if (type == DBUS_TYPE_OBJECT_PATH && !dbus_validate_path(x->buf, NULL)) { x->failed = 1; return; }
    const char *s = x->buf;
    if (!dbus_message_iter_append_basic(&x->it[x->depth], type, &s)) x->failed = 1;
  } else if (!dbus_message_iter_append_basic(&x->it[x->depth], type, p)) {
    x->failed = 1;
  }
}

/* Open a container: 'a' (sig = element), 'v' (sig = contents), 'r' struct, 'e' dict entry (sig NULL). */
void pd_open_container(pd_msg *x, int type, const char *sig) {
  if (x->failed) return;
  if (x->depth + 1 >= PD_DEPTH) { x->failed = 1; return; }
  if (!dbus_message_iter_open_container(&x->it[x->depth], type, sig, &x->it[x->depth + 1])) { x->failed = 1; return; }
  x->depth++;
}

void pd_close_container(pd_msg *x) {
  if (x->depth == 0) { x->failed = 1; return; }
  if (x->failed) {
    dbus_message_iter_abandon_container_if_open(&x->it[x->depth - 1], &x->it[x->depth]);
  } else if (!dbus_message_iter_close_container(&x->it[x->depth - 1], &x->it[x->depth])) {
    x->failed = 1;
  }
  x->depth--;
}

/* Send and free; the serial, or 0 when the message was malformed or could not be queued. */
uint32_t pd_send(DBusConnection *c, pd_msg *x) {
  dbus_uint32_t serial = 0;
  if (!x->failed && x->depth == 0 && !dbus_connection_send(c, x->m, &serial)) serial = 0;
  pd_free(x);
  return serial;
}

/* Write what is queued; 0 when the bus stopped reading. */
int pd_flush(DBusConnection *c) { return drain(c, after_ms(PD_WRITE_MS)); }
/* Messages read off the socket and not popped yet: poll would not wake for them. */
int pd_buffered(DBusConnection *c) { return dbus_connection_get_dispatch_status(c) == DBUS_DISPATCH_DATA_REMAINS; }

/* Send `call` (freed) and wait for its reply, positioned at the first argument. */
pd_msg *pd_call_block(DBusConnection *c, pd_msg *call, int timeout_ms, char *err, size_t errlen) {
  if (call->failed) { pd_free(call); strncpy(err, "malformed call", errlen); return NULL; }
  if (!drain(c, after_ms(timeout_ms))) { pd_free(call); strncpy(err, "the bus does not answer", errlen); return NULL; }
  DBusError e;
  dbus_error_init(&e);
  DBusMessage *r = dbus_connection_send_with_reply_and_block(c, call->m, timeout_ms, &e);
  pd_free(call);
  if (!r) { copy_error(&e, err, errlen); return NULL; }
  return wrap(r, 1);
}

/* The next incoming message without blocking (NULL: none), positioned at its first argument. Sets
 * *connected to 0 once the bus has gone. */
pd_msg *pd_pop(DBusConnection *c, int *connected) {
  *connected = dbus_connection_read_write(c, 0) ? 1 : 0;
  return wrap(dbus_connection_pop_message(c), 1);
}

/* Wait up to timeout_ms for input, then pop (for tests and blocking hosts). */
pd_msg *pd_wait(DBusConnection *c, int timeout_ms, int *connected) {
  DBusMessage *m = dbus_connection_pop_message(c);
  if (m) { *connected = 1; return wrap(m, 1); }
  *connected = dbus_connection_read_write(c, timeout_ms) ? 1 : 0;
  return wrap(dbus_connection_pop_message(c), 1);
}

int pd_kind(pd_msg *x) { return dbus_message_get_type(x->m); }
const char *pd_path(pd_msg *x) { return dbus_message_get_path(x->m); }
const char *pd_interface(pd_msg *x) { return dbus_message_get_interface(x->m); }
const char *pd_member(pd_msg *x) { return dbus_message_get_member(x->m); }
const char *pd_error_name(pd_msg *x) { return dbus_message_get_error_name(x->m); }
const char *pd_sender(pd_msg *x) { return dbus_message_get_sender(x->m); }
uint32_t pd_reply_serial(pd_msg *x) { return dbus_message_get_reply_serial(x->m); }

/* Reading: the current argument's type (0 at the end), its basic value, and moving through containers. */
int pd_arg_type(pd_msg *x) { return dbus_message_iter_get_arg_type(&x->it[x->depth]); }
void pd_get(pd_msg *x, void *out) { dbus_message_iter_get_basic(&x->it[x->depth], out); }
int pd_next(pd_msg *x) { return dbus_message_iter_next(&x->it[x->depth]); }
int pd_recurse(pd_msg *x) {
  if (x->depth + 1 >= PD_DEPTH) return 0;
  int t = dbus_message_iter_get_arg_type(&x->it[x->depth]);
  if (t != DBUS_TYPE_ARRAY && t != DBUS_TYPE_STRUCT && t != DBUS_TYPE_VARIANT && t != DBUS_TYPE_DICT_ENTRY) return 0;
  dbus_message_iter_recurse(&x->it[x->depth], &x->it[x->depth + 1]);
  x->depth++;
  return 1;
}
void pd_up(pd_msg *x) {
  if (x->depth > 0) x->depth--;
}
