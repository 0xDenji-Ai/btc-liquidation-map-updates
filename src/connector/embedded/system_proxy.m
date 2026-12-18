#import <Foundation/Foundation.h>
#import <CFNetwork/CFNetwork.h>

// Return only the destination-specific server and port; leave credentials in the OS.
char *fs_map_system_proxy(void) {
    @autoreleasepool {
        NSDictionary *settings = CFBridgingRelease(CFNetworkCopySystemProxySettings());
        if (!settings) return NULL;
        NSURL *url = [NSURL URLWithString:@"https://fapi.binance.com/"];
        NSArray *routes = CFBridgingRelease(CFNetworkCopyProxiesForURL((__bridge CFURLRef)url, (__bridge CFDictionaryRef)settings));
        NSDictionary *route = routes.firstObject;
        NSString *type = route[(__bridge NSString *)kCFProxyTypeKey];
        NSString *scheme = nil;
        if ([type isEqual:(__bridge NSString *)kCFProxyTypeSOCKS]) scheme = @"socks";
        if ([type isEqual:(__bridge NSString *)kCFProxyTypeHTTP] || [type isEqual:(__bridge NSString *)kCFProxyTypeHTTPS]) scheme = @"http";
        NSString *host = route[(__bridge NSString *)kCFProxyHostNameKey];
        NSNumber *port = route[(__bridge NSString *)kCFProxyPortNumberKey];
        if (!scheme || !host || !port) return NULL;
        NSData *data = [NSJSONSerialization dataWithJSONObject:@[scheme, host, port] options:0 error:nil];
        return strdup([[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding].UTF8String);
    }
}
void fs_map_free_proxy(char *value) { free(value); }
