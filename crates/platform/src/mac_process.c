// Keep Darwin's versioned libproc structs on the SDK side of the FFI.
#include <libproc.h>
#include <sys/proc_info.h>
#include <sys/stat.h>
#include <unistd.h>
#include <stdlib.h>
#include <stdint.h>
#include <errno.h>

typedef void (*file_callback)(void *, uint64_t, uint64_t);
typedef void (*process_callback)(void *, int, uint64_t, const char *, const char *);

// Report only file identities. No arguments, environment or open-file names leave libproc.
static void visit_files(int pid, void *ctx, file_callback file) {
    int n = proc_pidinfo(pid, PROC_PIDLISTFDS, 0, NULL, 0);
    if (n <= 0) return;
    int cap = n + 32 * sizeof(struct proc_fdinfo);
    struct proc_fdinfo *fds = malloc(cap);
    if (!fds) return;
    n = proc_pidinfo(pid, PROC_PIDLISTFDS, 0, fds, cap);
    for (int i = 0; i < n / (int)sizeof(*fds); ++i) {
        if (fds[i].proc_fdtype != PROX_FDTYPE_VNODE) continue;
        struct vnode_fdinfo info;
        if (proc_pidfdinfo(pid, fds[i].proc_fd, PROC_PIDFDVNODEINFO, &info, sizeof(info)) != sizeof(info)) continue;
        struct vinfo_stat *s = &info.pvi.vi_stat;
        if (S_ISREG(s->vst_mode)) file(ctx, (uint32_t)s->vst_dev, s->vst_ino);
    }
    free(fds);
}

// -1 means enumeration failed. A process can exit or restrict inspection during a scan.
int custodian_mac_processes(void *ctx, file_callback file, process_callback process) {
    int size = proc_listpids(PROC_UID_ONLY, getuid(), NULL, 0);
    if (size <= 0) return -1;
    int cap = size + 128 * sizeof(pid_t);
    pid_t *pids = malloc(cap);
    if (!pids) return -1;
    size = proc_listpids(PROC_UID_ONLY, getuid(), pids, cap);
    int observed = 0;
    for (int i = 0; i < size / (int)sizeof(pid_t); i++) {
        int pid = pids[i];
        if (pid <= 0 || pid == getpid()) continue;
        struct proc_taskallinfo task;
        if (proc_pidinfo(pid, PROC_PIDTASKALLINFO, 0, &task, sizeof(task)) != sizeof(task)) continue;
        if (task.pbsd.pbi_uid != getuid()) continue;
        char exe[PROC_PIDPATHINFO_MAXSIZE] = {0};
        proc_pidpath(pid, exe, sizeof(exe));
        struct proc_vnodepathinfo dirs;
        const char *cwd = proc_pidinfo(pid, PROC_PIDVNODEPATHINFO, 0, &dirs, sizeof(dirs)) == sizeof(dirs)
            ? dirs.pvi_cdir.vip_path : "";
        visit_files(pid, ctx, file);
        struct proc_bsdinfo end;
        if (proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &end, sizeof(end)) == sizeof(end)
            && end.pbi_start_tvsec == task.pbsd.pbi_start_tvsec
            && end.pbi_start_tvusec == task.pbsd.pbi_start_tvusec) {
            process(ctx, pid, task.ptinfo.pti_resident_size, exe[0] ? exe : task.pbsd.pbi_comm, cwd);
            ++observed;
        } else {
            process(ctx, 0, 0, "", ""); // Discard file observations for an expired identity.
        }
    }
    free(pids);
    return size > 0 && observed > 0 ? observed : -1;
}
