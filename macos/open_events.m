#import <AppKit/AppKit.h>
#import <CoreServices/CoreServices.h>

extern void qbt_receive_open(const char *value);

@interface QBTEventHandler : NSObject
@end
@implementation QBTEventHandler
- (void)openURL:(NSAppleEventDescriptor *)event reply:(NSAppleEventDescriptor *)reply {
    NSString *url = [event paramDescriptorForKeyword:keyDirectObject].stringValue;
    if (url) qbt_receive_open(url.UTF8String);
}
- (void)openDocuments:(NSAppleEventDescriptor *)event reply:(NSAppleEventDescriptor *)reply {
    NSAppleEventDescriptor *items = [event paramDescriptorForKeyword:keyDirectObject];
    for (NSInteger index = 1; index <= items.numberOfItems; ++index) {
        NSURL *url = [items descriptorAtIndex:index].fileURLValue;
        if (url.isFileURL) qbt_receive_open(url.fileSystemRepresentation);
    }
}
@end

void qbt_install_open_events(void) {
    [[NSNotificationCenter defaultCenter] addObserverForName:NSApplicationDidFinishLaunchingNotification
        object:nil queue:nil usingBlock:^(NSNotification * __unused note) {
            NSURL *url = [NSBundle.mainBundle URLForResource:@"icon" withExtension:@"icns"];
            NSImage *icon = url ? [[NSImage alloc] initWithContentsOfURL:url] : nil;
            if (icon.isValid) NSApp.applicationIconImage = icon;
        }];

    // AppKit installs its default Apple event handlers during start-up.
    [[NSNotificationCenter defaultCenter] addObserverForName:NSApplicationWillFinishLaunchingNotification
        object:nil queue:nil usingBlock:^(NSNotification * __unused note) {
            static QBTEventHandler *handler;
            handler = [QBTEventHandler new];
            NSAppleEventManager *events = NSAppleEventManager.sharedAppleEventManager;
            [events setEventHandler:handler andSelector:@selector(openURL:reply:)
                      forEventClass:kInternetEventClass andEventID:kAEGetURL];
            [events setEventHandler:handler andSelector:@selector(openDocuments:reply:)
                      forEventClass:kCoreEventClass andEventID:kAEOpenDocuments];
        }];
}
