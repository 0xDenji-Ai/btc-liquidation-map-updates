// BTC 清算地图 only. Keep Sparkle out of the order-flow executable and load
// only the framework embedded in this app's signed bundle.
#import <AppKit/AppKit.h>

@protocol FSUpdater <NSObject>
- (BOOL)startUpdater:(NSError **)error;
@property(nonatomic) BOOL automaticallyChecksForUpdates;
@property(nonatomic,readonly) BOOL sessionInProgress;
- (void)resetUpdateCycleAfterShortDelay;
@end

@interface FSUpdateController : NSObject
- (instancetype)initWithStartingUpdater:(BOOL)start updaterDelegate:(id)delegate userDriverDelegate:(id)driver;
@property(nonatomic,readonly) id<FSUpdater> updater;
- (IBAction)checkForUpdates:(id)sender;
@end

static NSString *const OverrideKey = @"FSMapFeedOverride";
static NSString *const AutomaticKey = @"FSMapAutomaticChecks";

static BOOL validFeed(NSString *s) {
    if (!s.length || s.length > 2048 || [s rangeOfCharacterFromSet:NSCharacterSet.whitespaceAndNewlineCharacterSet].location != NSNotFound) return NO;
    NSURLComponents *c = [NSURLComponents componentsWithString:s];
    return [c.scheme.lowercaseString isEqualToString:@"https"] && c.host.length > 0 &&
        !c.user && !c.password && !c.query && !c.fragment && c.URL &&
        [c.path.lowercaseString hasSuffix:@".xml"];
}
static NSWindow *mapWindow(void) {
    for (NSWindow *w in NSApp.windows) {
        if (w.isVisible && [w.title isEqualToString:@"BTC 清算地图"]) return w;
    }
    return NSApp.mainWindow ?: NSApp.keyWindow;
}
static void notice(NSString *title, NSString *detail) {
    NSAlert *alert = [NSAlert new];
    alert.messageText = title;
    alert.informativeText = detail;
    [alert addButtonWithTitle:@"知道了"];
    NSWindow *window=mapWindow();
    if (window) [alert beginSheetModalForWindow:window completionHandler:nil];
    else [alert runModal];
}

@interface FSMapUpdates : NSObject
@property(nonatomic,strong) FSUpdateController *controller;
@property(nonatomic,copy) NSString *startupError;
@property(nonatomic) BOOL showingSettings;
@end

@implementation FSMapUpdates
- (NSString *)feedURLStringForUpdater:(id)updater {
    NSString *custom = [NSUserDefaults.standardUserDefaults stringForKey:OverrideKey];
    if (validFeed(custom)) return custom;
    // The built-in feed is pinned by packaging. User-entered feeds require HTTPS.
    return [NSBundle.mainBundle objectForInfoDictionaryKey:@"SUFeedURL"];
}
- (BOOL)automatic {
    if (self.controller) return self.controller.updater.automaticallyChecksForUpdates;
    NSNumber *choice = [NSUserDefaults.standardUserDefaults objectForKey:AutomaticKey];
    return choice ? choice.boolValue : [[NSBundle.mainBundle objectForInfoDictionaryKey:@"SUEnableAutomaticChecks"] boolValue];
}
- (BOOL)startIfConfigured {
    if (self.controller) return YES;
    if (![self feedURLStringForUpdater:nil].length) return NO;
    NSURL *url = [NSBundle.mainBundle.privateFrameworksURL URLByAppendingPathComponent:@"Sparkle.framework"];
    NSBundle *framework = url ? [NSBundle bundleWithURL:url] : nil;
    NSError *error = nil;
    if (![framework loadAndReturnError:&error]) {
        self.startupError = @"找不到有效的 Sparkle 更新组件，请安装完整的清算地图。";
        return NO;
    }
    Class cls = [framework classNamed:@"SPUStandardUpdaterController"];
    FSUpdateController *controller = [[cls alloc] initWithStartingUpdater:NO updaterDelegate:self userDriverDelegate:nil];
    if (![controller.updater startUpdater:&error]) {
        self.startupError = error.localizedDescription ?: @"更新组件启动失败，请检查安装包。";
        return NO;
    }
    self.startupError = nil;
    self.controller = controller;
    return YES;
}
- (void)settings:(id)sender {
    if (self.showingSettings) return;
    if (self.controller.updater.sessionInProgress) {
        notice(@"正在检查或安装更新", @"请在当前更新结束后修改设置。");
        return;
    }
    NSWindow *window=mapWindow();
    if (!window || window.attachedSheet) return;
    self.showingSettings = YES;
    NSAlert *panel = [NSAlert new];
    panel.messageText = @"清算地图更新设置";
    NSString *builtIn = [NSBundle.mainBundle objectForInfoDictionaryKey:@"SUFeedURL"];
    panel.informativeText = builtIn.length ? @"留空恢复默认更新源。只接受通过本应用签名校验的更新。" : @"请填写发布者提供的 HTTPS 更新清单地址。只需设置一次。";
    [panel addButtonWithTitle:@"保存并检查"];
    [panel addButtonWithTitle:@"取消"];
    [panel addButtonWithTitle:@"仅保存"];
    NSTextField *url = [[NSTextField alloc] initWithFrame:NSMakeRect(0,36,310,26)];
    url.stringValue = [self feedURLStringForUpdater:nil] ?: @"";
    url.placeholderString = @"https://…/appcast.xml";
    NSButton *automatic = [NSButton checkboxWithTitle:@"每 6 小时检查新版，安装前询问我" target:nil action:nil];
    automatic.frame = NSMakeRect(0,0,310,26);
    automatic.state = self.automatic ? NSControlStateValueOn : NSControlStateValueOff;
    NSView *controls = [[NSView alloc] initWithFrame:NSMakeRect(0,0,310,64)];
    [controls addSubview:url];
    [controls addSubview:automatic];
    panel.accessoryView = controls;
    panel.window.initialFirstResponder = url;
    // Keep the settings on the map's display without running a nested
    // main loop that suspends the iced market-data event pump.
    [panel beginSheetModalForWindow:window completionHandler:^(NSModalResponse result) {
        self.showingSettings = NO;
        if (result != NSAlertFirstButtonReturn && result != NSAlertThirdButtonReturn) return;
        NSString *feed = [url.stringValue stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
        if (!feed.length) feed = builtIn;
        if (![feed isEqualToString:builtIn] && !validFeed(feed)) {
            notice(@"更新地址未保存", @"请填写以 https:// 开头、以 .xml 结尾的完整地址，不含密码、参数或片段。");
            return;
        }
        NSUserDefaults *defaults = NSUserDefaults.standardUserDefaults;
        if ([feed isEqualToString:builtIn]) [defaults removeObjectForKey:OverrideKey];
        else [defaults setObject:feed forKey:OverrideKey];
        BOOL enabled = automatic.state == NSControlStateValueOn;
        [defaults setBool:enabled forKey:AutomaticKey];
        if ([defaults boolForKey:AutomaticKey] != enabled ||
            ![[self feedURLStringForUpdater:nil] isEqualToString:feed]) {
            notice(@"设置保存失败", @"请检查当前用户的偏好设置权限。");
            return;
        }
        if (![self startIfConfigured]) {
            notice(@"暂时无法检查更新", self.startupError ?: @"请先配置更新源。");
            return;
        }
        self.controller.updater.automaticallyChecksForUpdates = enabled;
        [self.controller.updater resetUpdateCycleAfterShortDelay];
        if (result == NSAlertFirstButtonReturn) [self check:nil];
    }];
}
- (void)check:(id)sender {
    if (self.showingSettings) return;
    if (![self feedURLStringForUpdater:nil].length) { [self settings:nil]; return; }
    if (![self startIfConfigured]) { notice(@"更新组件不可用", self.startupError); return; }
    [self.controller checkForUpdates:sender];
}
- (void)install {
    NSMenu *menu = NSApp.mainMenu.itemArray.firstObject.submenu;
    if (menu && menu.numberOfItems > 0) {
        NSMenuItem *check = [menu insertItemWithTitle:@"检查更新…" action:@selector(check:) keyEquivalent:@"" atIndex:1];
        check.target = self;
        NSMenuItem *settings = [menu insertItemWithTitle:@"更新设置…" action:@selector(settings:) keyEquivalent:@"" atIndex:2];
        settings.target = self;
    }
    [self startIfConfigured];
}
@end

const char *fs_map_version(void) {
    static NSString *version;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        version = [[NSBundle.mainBundle objectForInfoDictionaryKey:@"CFBundleShortVersionString"] copy];
    });
    return version.UTF8String;
}

void fs_map_update_action(int action) {
    dispatch_async(dispatch_get_main_queue(), ^{
        static FSMapUpdates *service;
        if (!service) { service = [FSMapUpdates new]; [service install]; }
        if (action == 1) [service check:nil];
        if (action == 2) [service settings:nil];
    });
}
