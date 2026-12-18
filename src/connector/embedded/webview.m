#import <Cocoa/Cocoa.h>
#import <WebKit/WebKit.h>

typedef void (*ChartReply)(void *, const char *);
// Report transport results only. The page's login form, request body and response are untouched.
@interface FSLoginTransport : NSObject <WKScriptMessageHandler>
@property(nonatomic,strong) NSTextField *status;
@end
@implementation FSLoginTransport
- (void)userContentController:(WKUserContentController *)controller didReceiveScriptMessage:(WKScriptMessage *)message {
    if (!message.frameInfo.mainFrame || ![@[@"coinank.com",@"cn.coinank.com"] containsObject:message.frameInfo.securityOrigin.host]) return;
    NSDictionary *info=[message.body isKindOfClass:NSDictionary.class]?message.body:nil;
    NSString *host=info[@"host"];
    if (![@[@"api.coinank.com",@"api-cn.coinank.com"] containsObject:host]) return;
    NSNumber *code=info[@"status"];
    if (![code isKindOfClass:NSNumber.class]) return;
    NSInteger status=code.integerValue;
    if (status<0 || status>599) return;
    self.status.stringValue=status==0
        ? [NSString stringWithFormat:@"%@ · 未收到可读取的 HTTP 响应",host]
        : [NSString stringWithFormat:@"%@ · HTTP %ld",host,(long)status];
    NSLog(@"CoinAnk login transport: %@ HTTP %ld",host,(long)status);
}
@end

static void installLoginDiagnostic(WKWebViewConfiguration *config, FSLoginTransport *observer) {
    NSString *js=@"(()=>{if(!['coinank.com','cn.coinank.com'].includes(location.hostname))return;"
        @"const open=XMLHttpRequest.prototype.open;XMLHttpRequest.prototype.open=function(method,url){"
        @"const result=open.apply(this,arguments);"
        @"try{const u=new URL(url,location.href);if(method.toUpperCase()==='POST'&&['/api/User/login','//api/User/login'].includes(u.pathname)&&['api.coinank.com','api-cn.coinank.com'].includes(u.hostname)){"
        @"this.addEventListener('loadend',()=>window.webkit.messageHandlers.orderflowLogin.postMessage({host:u.hostname,status:this.status}),{once:true});}}catch{}return result;};})()";
    [config.userContentController addScriptMessageHandler:observer name:@"orderflowLogin"];
    [config.userContentController addUserScript:[[WKUserScript alloc]initWithSource:js injectionTime:WKUserScriptInjectionTimeAtDocumentStart forMainFrameOnly:YES]];
}

@interface FSChartPage : NSObject <WKNavigationDelegate,WKUIDelegate,NSWindowDelegate>
@property(nonatomic,strong) WKWebView *view;
@property(nonatomic,strong) NSWindow *window;
@property(nonatomic,strong) NSURL *url;
@property(nonatomic,copy) NSString *name;
@property(nonatomic,copy) NSString *failure;
@property(nonatomic) NSTimeInterval loaded;
@property(nonatomic) BOOL chartRead;
@property(nonatomic) NSTimeInterval demand;
@property(nonatomic,strong) NSMutableArray<NSWindow *> *popups;
@property(nonatomic,strong) FSLoginTransport *loginObserver;
@property(nonatomic) NSTimeInterval lastHomeReturn;
@end

static NSURL *coinAnkURL(BOOL regional) {
    NSString *host = regional ? @"cn.coinank.com" : @"coinank.com";
    return [NSURL URLWithString:[NSString stringWithFormat:@"https://%@/zh/chart/derivatives/liq-map",host]];
}

@implementation FSChartPage
- (void)selectCoinAnkSite:(NSSegmentedControl *)sender {
    BOOL regional = sender.selectedSegment == 1;
    self.url = coinAnkURL(regional);
    [NSUserDefaults.standardUserDefaults setBool:regional forKey:@"CoinAnkRegionalSite"];
    [self loadMap];
}
- (void)returnToMap:(id)sender {
    [self loadMap];
}
- (void)installCoinAnkControls {
    NSSegmentedControl *sites = [NSSegmentedControl segmentedControlWithLabels:@[@"主站 coinank.com", @"中文线路 cn.coinank.com"] trackingMode:NSSegmentSwitchTrackingSelectOne target:self action:@selector(selectCoinAnkSite:)];
    sites.selectedSegment = [self.url.host isEqual:@"cn.coinank.com"] ? 1 : 0;
    NSButton *back = [NSButton buttonWithTitle:@"返回清算图" target:self action:@selector(returnToMap:)];
    self.loginObserver.status=[NSTextField labelWithString:@""];
    self.loginObserver.status.font=[NSFont systemFontOfSize:11];
    NSStackView *bar = [NSStackView stackViewWithViews:@[sites,back,self.loginObserver.status]];
    bar.spacing = 8;
    NSView *content = [[NSView alloc] initWithFrame:self.view.frame];
    self.window.contentView = content;
    bar.translatesAutoresizingMaskIntoConstraints = NO;
    self.view.translatesAutoresizingMaskIntoConstraints = NO;
    [content addSubview:bar];
    [content addSubview:self.view];
    [NSLayoutConstraint activateConstraints:@[
        [bar.leadingAnchor constraintEqualToAnchor:content.leadingAnchor constant:10],
        [bar.topAnchor constraintEqualToAnchor:content.topAnchor constant:6],
        [self.view.topAnchor constraintEqualToAnchor:bar.bottomAnchor constant:6],
        [self.view.leadingAnchor constraintEqualToAnchor:content.leadingAnchor],
        [self.view.trailingAnchor constraintEqualToAnchor:content.trailingAnchor],
        [self.view.bottomAnchor constraintEqualToAnchor:content.bottomAnchor]
    ]];
}

- (void)loadMap {
    self.loaded=NSProcessInfo.processInfo.systemUptime;
    self.failure=nil;
    self.chartRead=NO;
    NSMutableURLRequest *request=[NSMutableURLRequest requestWithURL:self.url];
    request.timeoutInterval=25;
    [self.view loadRequest:request];
}
- (void)webView:(WKWebView *)web didFailProvisionalNavigation:(WKNavigation *)nav withError:(NSError *)error {
    if (error.code!=NSURLErrorCancelled) self.failure=@"内置网页连接失败";
}
- (void)webView:(WKWebView *)web didFailNavigation:(WKNavigation *)nav withError:(NSError *)error {
    [self webView:web didFailProvisionalNavigation:nav withError:error];
}
- (void)webViewWebContentProcessDidTerminate:(WKWebView *)web {
    self.failure=@"内置网页需要重新加载";
}
- (WKWebView *)webView:(WKWebView *)web createWebViewWithConfiguration:(WKWebViewConfiguration *)config forNavigationAction:(WKNavigationAction *)action windowFeatures:(WKWindowFeatures *)features {
    if (!self.window.isVisible) return nil;
    WKWebView *child=[[WKWebView alloc] initWithFrame:NSMakeRect(0,0,700,650) configuration:config];
    child.UIDelegate=self;
    NSWindow *popup=[[NSWindow alloc] initWithContentRect:child.frame styleMask:NSWindowStyleMaskTitled|NSWindowStyleMaskClosable|NSWindowStyleMaskResizable backing:NSBackingStoreBuffered defer:NO];
    popup.releasedWhenClosed=NO;popup.title=self.name;popup.contentView=child;popup.delegate=self;
    [self.popups addObject:popup];[popup center];[popup makeKeyAndOrderFront:nil];
    return child;
}
- (void)webViewDidClose:(WKWebView *)web { [web.window close]; }
- (void)windowWillClose:(NSNotification *)note { [self.popups removeObject:note.object]; }
@end

static NSMutableDictionary<NSNumber *,FSChartPage *> *pages;
static FSChartPage *chartPage(int site) {
    if (!pages) {
        pages=[NSMutableDictionary new];
        [NSTimer scheduledTimerWithTimeInterval:60 repeats:YES block:^(NSTimer *timer){
            for (NSNumber *key in pages.allKeys) {
                FSChartPage *p=pages[key];
                if (!p.window.visible && !p.popups.count && NSProcessInfo.processInfo.systemUptime-p.demand>150) {
                    [p.view stopLoading]; [pages removeObjectForKey:key];
                }
            }
        }];
    }
    FSChartPage *p=pages[@(site)];
    if (!p) {
        p=[FSChartPage new];
        p.name=site==0?@"CoinAnk":@"CoinGlass";
        p.url=site==0 ? coinAnkURL([NSUserDefaults.standardUserDefaults boolForKey:@"CoinAnkRegionalSite"]) : [NSURL URLWithString:@"https://www.coinglass.com/zh/pro/futures/LiquidationMap"];
        WKWebViewConfiguration *cfg=[WKWebViewConfiguration new];
        cfg.websiteDataStore=WKWebsiteDataStore.defaultDataStore;
        if (site==0) {p.loginObserver=[FSLoginTransport new];installLoginDiagnostic(cfg,p.loginObserver);}
        p.view=[[WKWebView alloc] initWithFrame:NSMakeRect(0,0,1100,760) configuration:cfg];
        p.view.navigationDelegate=p;p.view.UIDelegate=p;
        p.window=[[NSWindow alloc] initWithContentRect:p.view.frame styleMask:NSWindowStyleMaskTitled|NSWindowStyleMaskClosable|NSWindowStyleMaskResizable backing:NSBackingStoreBuffered defer:NO];
        NSString *appName=[NSBundle.mainBundle objectForInfoDictionaryKey:@"CFBundleDisplayName"] ?: @"BTC 订单流";
        p.window.title=[NSString stringWithFormat:@"%@ · %@",appName,p.name];
        p.window.releasedWhenClosed=NO;p.window.contentView=p.view;
        if (site==0) [p installCoinAnkControls];
        p.popups=[NSMutableArray new]; [p.window center]; pages[@(site)]=p;
        [p loadMap];
    }
    p.demand=NSProcessInfo.processInfo.systemUptime;
    return p;
}

void fs_chart_show(int site) {
    dispatch_async(dispatch_get_main_queue(), ^{
        FSChartPage *p=chartPage(site);
        [p.window makeKeyAndOrderFront:nil];[NSApp activateIgnoringOtherApps:YES];
    });
}

void fs_chart_read_with_refresh(int site,int force,const char *source,void *context,ChartReply callback) {
    NSString *script=[NSString stringWithUTF8String:source];
    dispatch_async(dispatch_get_main_queue(), ^{
        FSChartPage *p=chartPage(site);
        NSTimeInterval age=NSProcessInfo.processInfo.systemUptime-p.loaded;
        BOOL onMap=[p.view.URL.host isEqual:p.url.host] && [p.view.URL.path isEqual:p.url.path];
        BOOL returnedHome=[p.view.URL.host isEqual:p.url.host] && ([@[@"/",@"/zh",@"/zh/"] containsObject:p.view.URL.path]);
        BOOL unattended=!p.window.isVisible && !p.popups.count;
        if (unattended && p.view.loading && age>35) {
            [p.view stopLoading]; [p loadMap];
            callback(context,"{\"error\":\"内置网页加载中\"}");return;
        }
        BOOL backgroundReload=!p.window.isVisible && ((!onMap && age>8) || (p.failure && age>15) || (onMap && site==1 && p.chartRead && age>60));
        // CoinGlass can return the top-level web view to /zh after login.
        // Do not leave that home page pinned while the map waits for data.
        // Never navigate a sign-in form or interrupt a child sign-in flow.
        BOOL resumeMap=returnedHome && !p.popups.count && !p.view.loading
            && (force || (age>8 && (!p.lastHomeReturn || NSProcessInfo.processInfo.systemUptime-p.lastHomeReturn>60)));
        if (!p.popups.count && !p.view.loading && ((backgroundReload && !returnedHome) || resumeMap || (force && onMap && unattended))) {
            if (resumeMap) p.lastHomeReturn=NSProcessInfo.processInfo.systemUptime;
            [p loadMap];
        }
        if (p.view.loading || !onMap || p.failure) {
            NSString *error=p.failure ?: (p.window.isVisible && !onMap?@"请在内置窗口完成登录":@"内置网页加载中");
            callback(context,[[NSString stringWithFormat:@"{\"error\":\"%@ %@\"}",p.name,error] UTF8String]);return;
        }
        __block BOOL delivered=NO;
        void (^finish)(NSString *)=^(NSString *json){ if (!delivered) { delivered=YES;callback(context,json.UTF8String); } };
        [p.view evaluateJavaScript:script completionHandler:^(id value,NSError *error){
            NSString *json=!error && [value isKindOfClass:NSString.class]?value:@"{\"error\":\"内置图表尚未就绪\"}";
            if ([json hasPrefix:@"{\"mark\":"] || [json hasPrefix:@"{\"unchanged\":true"]) p.chartRead=YES;
            BOOL stuckChart=age>35 && ([json containsString:@"图表加载中"] || [json containsString:@"内置页加载中"] || [json containsString:@"内置图表尚未就绪"]);
            BOOL staleChart=site==0 && ([json containsString:@"网页刷新滞后"] || [json containsString:@"网页未取得新数据"]);
            if(!p.window.isVisible && !p.popups.count && age>20 && !p.view.loading &&
               (stuckChart || staleChart)) {
                [p loadMap];
            }
            finish(json);
        }];
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW,10*NSEC_PER_SEC),dispatch_get_main_queue(), ^{finish(@"{\"error\":\"内置网页读取超时\"}");});
    });
}
