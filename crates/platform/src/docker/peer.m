// Authenticate the process on this socket, before sending any Engine request.
// Matching a process by PID alone would race PID reuse. The kernel-issued audit
// token includes the process incarnation as well as the uid.
#import <Foundation/Foundation.h>
#import <Security/Security.h>
#import <sys/socket.h>
#import <sys/un.h>
#import <unistd.h>
#import <bsm/libbsm.h>
#import <libproc.h>

int custodian_docker_peer(int fd) {
    @autoreleasepool {
        audit_token_t token = {};
        socklen_t size = sizeof(token);
        if (getsockopt(fd, SOL_LOCAL, LOCAL_PEERTOKEN, &token, &size) ||
            size != sizeof(token) || audit_token_to_euid(token) != geteuid()) return 0;
        NSDictionary *attributes = @{
            (__bridge NSString *)kSecGuestAttributeAudit :
                [NSData dataWithBytes:&token length:sizeof(token)]
        };
        SecCodeRef peer = NULL;
        if (SecCodeCopyGuestWithAttributes(NULL, (__bridge CFDictionaryRef)attributes,
                                           kSecCSDefaultFlags, &peer) != errSecSuccess) return 0;
        char executable[PROC_PIDPATHINFO_MAXSIZE] = {};
        SecRequirementRef requirement = NULL;
        // Require Docker's Developer ID signature AND the backend executable.
        // The Docker app shares its signing identifier with other helpers.
        bool valid = proc_pidpath(audit_token_to_pid(token), executable, sizeof(executable)) > 0 &&
            !strcmp(executable, "/Applications/Docker.app/Contents/MacOS/com.docker.backend") &&
            SecRequirementCreateWithString(
                CFSTR("anchor apple generic and identifier \"com.docker.docker\" and "
                      "certificate leaf[subject.OU] = \"9BNSXJN65R\" and "
                      "certificate leaf[field.1.2.840.113635.100.6.1.13] exists"),
                kSecCSDefaultFlags, &requirement) == errSecSuccess &&
            SecCodeCheckValidity(peer, kSecCSDefaultFlags, requirement) == errSecSuccess;
        if (requirement) CFRelease(requirement);
        CFRelease(peer);
        return valid;
    }
}

// A default-path Docker.raw may be a stale copy after a disk migration.
// Require an open reference from the current user's local VM service.
int custodian_docker_disk(const char *path) {
    pid_t pids[64];
    int bytes = proc_listpidspath(PROC_UID_ONLY, geteuid(), path, 0, pids, sizeof(pids));
    if (bytes <= 0 || bytes >= (int)sizeof(pids)) return 0;
    for (int i = 0; i < bytes / (int)sizeof(pid_t); i++) {
        char exe[PROC_PIDPATHINFO_MAXSIZE] = {};
        if (proc_pidpath(pids[i], exe, sizeof(exe)) > 0 &&
            !strcmp(exe, "/System/Library/Frameworks/Virtualization.framework/Versions/A/"
                         "XPCServices/com.apple.Virtualization.VirtualMachine.xpc/Contents/MacOS/"
                         "com.apple.Virtualization.VirtualMachine")) return 1;
    }
    return 0;
}
