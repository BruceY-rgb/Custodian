// Foundation returns the exact resulting URL, including collision-renamed items.
// Only the selected ordinary file or verified folder is sent to Finder. No Trash enumeration.
#import <Foundation/Foundation.h>
#import <AppKit/NSWorkspace.h>
#import <sys/stat.h>
#import <sys/param.h>
#import <fcntl.h>
#import <unistd.h>
#import <stdio.h>
#import <string.h>

int custodian_mac_trash(const char *name, int verified_fd, int directory, char *result, size_t capacity,
                        char *error, size_t error_capacity) {
    @autoreleasepool {
        NSFileManager *manager = [NSFileManager defaultManager];
        NSURL *input = [NSURL fileURLWithFileSystemRepresentation:name isDirectory:directory != 0 relativeToURL:nil];
        NSURL *ref = input.fileReferenceURL;
        struct stat target, resolved;
        const char *resolved_path = ref.filePathURL.fileSystemRepresentation;
        if (!resolved_path || strcmp(resolved_path, name) != 0
            || fstat(verified_fd, &target) || lstat(resolved_path, &resolved)
            || (directory ? !S_ISDIR(resolved.st_mode) : (!S_ISREG(resolved.st_mode) || resolved.st_nlink != 1))
            || resolved.st_dev != target.st_dev || resolved.st_ino != target.st_ino) {
            snprintf(error, error_capacity, "原文件引用已变化");
            return -1;
        }
        NSURL *trashed = nil;
        NSError *failure = nil;
        if (![manager trashItemAtURL:ref resultingItemURL:&trashed error:&failure]) {
            snprintf(error, error_capacity, "%s", failure.localizedDescription.UTF8String ?: "系统废纸篓不可用");
            return -1;
        }
        const char *path = trashed.filePathURL.fileSystemRepresentation;
        char actual[MAXPATHLEN] = {0};
        if (!path || fcntl(verified_fd, F_GETPATH, actual) != 0 || strcmp(actual, path) != 0
            || strlen(path) >= capacity) {
            snprintf(error, error_capacity, "系统已受理，废纸篓位置无法与原文件句柄相互核验");
            return -1;
        }
        strlcpy(result, path, capacity);
        return 0;
    }
}

int custodian_mac_reveal(const char *path) {
    @autoreleasepool {
        NSURL *url = [NSURL fileURLWithFileSystemRepresentation:path isDirectory:NO relativeToURL:nil];
        if (!url) return -1;
        [[NSWorkspace sharedWorkspace] activateFileViewerSelectingURLs:@[url]];
        return 0;
    }
}

#import <AppKit/NSOpenPanel.h>

int custodian_choose_project(char *result, size_t capacity) {
    @autoreleasepool {
        if (![NSThread isMainThread]) return -1;
        NSOpenPanel *panel = [NSOpenPanel openPanel];
        panel.canChooseDirectories = YES;
        panel.canChooseFiles = NO;
        panel.canCreateDirectories = NO;
        panel.allowsMultipleSelection = NO;
        panel.resolvesAliases = NO;
        panel.prompt = @"选择项目";
        panel.message = @"选择一个项目文件夹。返回后点击「只读扫描」检查文件。";
        if ([panel runModal] != NSModalResponseOK) return 0;
        NSURL *folder = panel.URL;
        if (!folder.isFileURL || ![folder getFileSystemRepresentation:result maxLength:capacity]) return -1;
        return 1;
    }
}
