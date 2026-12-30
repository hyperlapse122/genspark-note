#import <CoreWLAN/CoreWLAN.h>
#import <Foundation/Foundation.h>
#import <CoreLocation/CoreLocation.h>
#import <SecurityFoundation/SFAuthorization.h>

typedef struct {
    char name[32];
    int active;
    size_t ssid_len;
    uint8_t ssid[32];
} NoteInterface;

static CWInterface *interface_named(const char *name) {
    return [[CWWiFiClient sharedWiFiClient] interfaceWithName:@(name)];
}

static int error_code(NSError *error) {
    if (error == nil) return -1;
    switch (error.code) {
        case kCWOperationNotPermittedErr:
            return -2;
        default:
            return -1;
    }
}

size_t note_wlan_interfaces(NoteInterface *out, size_t capacity) {
    @autoreleasepool {
        size_t count = 0;
        for (CWInterface *wifi in [CWWiFiClient sharedWiFiClient].interfaces) {
            if (!wifi.powerOn || wifi.interfaceName == nil) continue;
            if (count == capacity) return count;
            NoteInterface *entry = &out[count++];
            strlcpy(entry->name, wifi.interfaceName.UTF8String, sizeof entry->name);
            NSData *ssid = wifi.ssidData;
            entry->active = ssid != nil || wifi.rssiValue != 0;
            if (ssid.length <= sizeof entry->ssid && ssid.length != 0) {
                entry->ssid_len = ssid.length;
                [ssid getBytes:entry->ssid length:ssid.length];
            }
        }
        return count;
    }
}

static BOOL same_network(CWInterface *wifi, NSData *target) {
    return [wifi.ssidData isEqualToData:target];
}

int note_wlan_has_profile(const char *name, const uint8_t *ssid, size_t len) {
    @autoreleasepool {
        CWInterface *wifi = interface_named(name);
        CWConfiguration *configuration = wifi.configuration;
        if (configuration == nil) return -2;
        NSData *target = [NSData dataWithBytes:ssid length:len];
        for (CWNetworkProfile *profile in configuration.networkProfiles) {
            if ([profile.ssidData isEqualToData:target]) return 1;
        }
        return 0;
    }
}

// Without Location Services macOS returns the networks but hides their names.
static BOOL names_hidden(CWInterface *wifi) {
    NSSet<CWNetwork *> *networks = wifi.cachedScanResults;
    for (CWNetwork *network in networks) {
        if (network.ssidData != nil) return NO;
    }
    return networks.count != 0;
}

// Returns 1 if the network is not visible yet.
int note_wlan_join(const char *name, const uint8_t *ssid, size_t len, const char *password) {
    @autoreleasepool {
        CWInterface *wifi = interface_named(name);
        if (wifi == nil || !wifi.powerOn) return -1;
        // Refuse to take over an active interface if Location Services hide its SSID.
        if (wifi.ssidData == nil && wifi.rssiValue != 0) return -2;
        NSData *target = [NSData dataWithBytes:ssid length:len];
        NSError *error = nil;
        CWNetwork *network = [[wifi scanForNetworksWithSSID:target includeHidden:YES error:&error] anyObject];
        // note_wlan_leave needs the name to tell that the interface is on the Note.
        if (network == nil ? names_hidden(wifi) : network.ssidData == nil) return -2;
        if (network == nil) return error_code(error) == -2 ? -2 : 1;
        return [wifi associateToNetwork:network password:@(password) error:&error] ? 0 : error_code(error);
    }
}

int note_wlan_leave(const char *name, const uint8_t *ssid, size_t len, int keep_profile) {
    @autoreleasepool {
        CWInterface *wifi = interface_named(name);
        if (wifi == nil) return -1;
        NSData *target = [NSData dataWithBytes:ssid length:len];
        CWMutableConfiguration *configuration = [wifi.configuration mutableCopy];
        if (configuration == nil) return -2;
        NSMutableOrderedSet<CWNetworkProfile *> *profiles = [configuration.networkProfiles mutableCopy];
        if (!keep_profile) {
            NSIndexSet *temporary = [profiles indexesOfObjectsPassingTest:^BOOL(CWNetworkProfile *profile, NSUInteger index, BOOL *stop) {
                (void) index;
                (void) stop;
                return [profile.ssidData isEqualToData:target];
            }];
            if (temporary.count != 0) {
                [profiles removeObjectsAtIndexes:temporary];
                configuration.networkProfiles = profiles;
                NSError *error = nil;
                SFAuthorization *authorization = [SFAuthorization authorization];
                if (![wifi commitConfiguration:configuration authorization:authorization error:&error]) {
                    if (same_network(wifi, target)) [wifi disassociate];
                    return error_code(error);
                }
            }
        }
        if (same_network(wifi, target)) [wifi disassociate];
        if (same_network(wifi, target)) return -1;
        if (wifi.ssidData == nil && wifi.rssiValue != 0) return -2;
        return 0;
    }
}

int note_wlan_request_location(void) {
    @autoreleasepool {
        CLLocationManager *manager = [[CLLocationManager alloc] init];
        if (manager.authorizationStatus == kCLAuthorizationStatusNotDetermined) {
            [manager requestWhenInUseAuthorization];
            NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:30];
            while (manager.authorizationStatus == kCLAuthorizationStatusNotDetermined
                   && deadline.timeIntervalSinceNow > 0) {
                [[NSRunLoop currentRunLoop] runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.1]];
            }
        }
        // macOS can still hide the names when another app, such as a terminal, started this process.
        return manager.authorizationStatus == kCLAuthorizationStatusAuthorizedAlways
            && !names_hidden([CWWiFiClient sharedWiFiClient].interface);
    }
}
