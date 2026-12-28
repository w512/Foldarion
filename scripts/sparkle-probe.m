// Stands in for Foldarion in scripts/check-sparkle-macos.py, with the same
// framework. Only this temporary app takes the local test update by itself.
#import <AppKit/AppKit.h>
#import <Sparkle/Sparkle.h>

@interface Driver : SPUStandardUserDriver
@end
@implementation Driver
- (void)showUpdateFoundWithAppcastItem:(SUAppcastItem *)item state:(SPUUserUpdateState *)state reply:(void (^)(SPUUserUpdateChoice))reply {
    reply(SPUUserUpdateChoiceInstall);
}
- (void)showReadyToInstallAndRelaunch:(void (^)(SPUUserUpdateChoice))reply {
    reply(SPUUserUpdateChoiceInstall);
}
- (void)showUpdaterError:(NSError *)error acknowledgement:(void (^)(void))done {
    NSLog(@"Install failed: %@", error);
    exit(7);
}
@end

static void answer(NSString *text) {
    puts(text.UTF8String);
    exit(0);
}

/// The answers of a check without an installation.
@interface Look : NSObject <SPUUpdaterDelegate>
@end
@implementation Look
- (void)updater:(SPUUpdater *)updater didFindValidUpdate:(SUAppcastItem *)item {
    answer([@"available:" stringByAppendingString:item.versionString]);
}
- (void)updaterDidNotFindUpdate:(SPUUpdater *)updater error:(NSError *)error {
    answer(@"current");
}
- (void)updater:(SPUUpdater *)updater didAbortWithError:(NSError *)error {
    answer([NSString stringWithFormat:@"error:%ld", (long)error.code]);
}
@end

int main(void) {
    @autoreleasepool {
        NSBundle *bundle = NSBundle.mainBundle;
        if (![bundle.bundleIdentifier hasPrefix:@"app.foldarion.probe."]) return 1;
        if ([bundle objectForInfoDictionaryKey:@"ProbeInstalled"]) {
            NSURL *marker = [bundle.bundleURL.URLByDeletingLastPathComponent URLByAppendingPathComponent:@"restarted"];
            return [@"ok" writeToURL:marker atomically:YES encoding:NSUTF8StringEncoding error:NULL] ? 0 : 8;
        }
        [NSApplication sharedApplication];
        [NSApp finishLaunching];
        BOOL install = getenv("FOLDARION_TEST_INSTALL") != NULL;
        Look *look = [Look new];
        Driver *driver = [[Driver alloc] initWithHostBundle:bundle delegate:nil];
        SPUUpdater *updater = [[SPUUpdater alloc] initWithHostBundle:bundle applicationBundle:bundle
            userDriver:driver delegate:install ? nil : look];
        if (![updater startUpdater:NULL]) return 9;
        if (install) {
            [updater checkForUpdates];
        } else {
            [updater checkForUpdateInformation];
        }
        // An accepted update ends the process from inside the loop.
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 45 * NSEC_PER_SEC), dispatch_get_main_queue(), ^{
            exit(6);
        });
        [NSApp run];
    }
}
