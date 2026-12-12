#include <SystemConfiguration/SystemConfiguration.h>
#include <dispatch/dispatch.h>
#include <errno.h>
#include <unistd.h>
#include <xpc/xpc.h>

static const char service[] = "tools.iasis.gateway";

// Zero checks the broker without opening a device. For an IOKit attachment
// the reply transfers a frame socket, never a BPF device descriptor.
int iasis_network_open(uint64_t target) {
    xpc_connection_t connection = xpc_connection_create_mach_service(
        service, NULL, XPC_CONNECTION_MACH_SERVICE_PRIVILEGED);
    xpc_connection_set_event_handler(connection, ^(xpc_object_t event) { (void)event; });
    int error = xpc_connection_set_peer_team_identity_requirement(connection, "iasis-gateway");
    if (error != 0) {
        xpc_connection_cancel(connection);
        return -EACCES;
    }
    xpc_connection_activate(connection);
    xpc_object_t request = xpc_dictionary_create(NULL, NULL, 0);
    if (target == 0) {
        xpc_dictionary_set_bool(request, "check", true);
    } else {
        xpc_dictionary_set_uint64(request, "attachment", target);
    }
    dispatch_semaphore_t done = dispatch_semaphore_create(0);
    __block xpc_object_t reply;
    xpc_connection_send_message_with_reply(connection, request, NULL, ^(xpc_object_t response) {
        reply = response;
        dispatch_semaphore_signal(done);
    });
    long timeout = dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 3 * NSEC_PER_SEC));
    xpc_connection_cancel(connection);
    if (timeout != 0) return -ETIMEDOUT;
    if (reply == XPC_ERROR_PEER_CODE_SIGNING_REQUIREMENT) return -EACCES;
    if (xpc_get_type(reply) != XPC_TYPE_DICTIONARY) return -ENOTCONN;
    error = (int)xpc_dictionary_get_int64(reply, "error");
    if (error != 0) return -error;
    if (target == 0) return xpc_dictionary_get_bool(reply, "ready") ? 0 : -ENOTCONN;
    int fd = xpc_dictionary_dup_fd(reply, "frames");
    return fd >= 0 ? fd : -ENOTCONN;
}

int iasis_network_listen(int (*open_frames)(uint64_t)) {
    if (geteuid() != 0) return EPERM;
    xpc_connection_t listener = xpc_connection_create_mach_service(
        service, NULL, XPC_CONNECTION_MACH_SERVICE_LISTENER);
    // Retain the listener for the lifetime of dispatch_main.
    __attribute__((objc_precise_lifetime)) xpc_connection_t owner = listener;
    int error = xpc_connection_set_peer_team_identity_requirement(owner, "iasisd");
    if (error != 0) {
        xpc_connection_cancel(owner);
        return error;
    }

    xpc_connection_set_event_handler(owner, ^(xpc_object_t peer) {
        if (xpc_get_type(peer) != XPC_TYPE_CONNECTION) return;
        xpc_connection_set_event_handler(peer, ^(xpc_object_t request) {
            if (xpc_get_type(request) != XPC_TYPE_DICTIONARY) return;
            xpc_object_t reply = xpc_dictionary_create_reply(request);
            if (reply == NULL) return;
            xpc_connection_t client = xpc_dictionary_get_remote_connection(request);
            uid_t uid = 0;
            CFStringRef user = SCDynamicStoreCopyConsoleUser(NULL, &uid, NULL);
            bool is_console_user = user != NULL && uid != 0 && uid == xpc_connection_get_euid(client);
            if (user != NULL) CFRelease(user);
            uint64_t attachment = xpc_dictionary_get_uint64(request, "attachment");
            if (!is_console_user) {
                xpc_dictionary_set_int64(reply, "error", EACCES);
            } else if (xpc_dictionary_get_bool(request, "check")) {
                xpc_dictionary_set_bool(reply, "ready", true);
            } else if (attachment == 0) {
                xpc_dictionary_set_int64(reply, "error", EINVAL);
            } else {
                int fd = open_frames(attachment);
                if (fd >= 0) {
                    xpc_dictionary_set_fd(reply, "frames", fd);
                    close(fd);
                } else {
                    xpc_dictionary_set_int64(reply, "error", ENODEV);
                }
            }
            xpc_connection_send_message(client, reply);
        });
        xpc_connection_activate(peer);
    });
    xpc_connection_activate(owner);
    dispatch_main();
}
