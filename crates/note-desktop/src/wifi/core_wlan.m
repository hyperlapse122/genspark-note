#import <CoreWLAN/CoreWLAN.h>
#import <Foundation/Foundation.h>
#import <CoreWLAN/CoreWLANUtil.h>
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

int note_wlan_join(const char *name, const uint8_t *ssid, size_t len, const char *password) {
    @autoreleasepool {
        CWInterface *wifi = interface_named(name);
        if (wifi == nil || !wifi.powerOn) return -1;
        // Refuse to take over an active interface if Location Services hide its SSID.
        if (wifi.ssidData == nil && wifi.rssiValue != 0) return -2;
        NSData *target = [NSData dataWithBytes:ssid length:len];
        NSError *error = nil;
        CWNetwork *network = [[wifi scanForNetworksWithSSID:target includeHidden:YES error:&error] anyObject];
        if (network == nil) return error_code(error);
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

int note_wlan_current(const char *name, const uint8_t *ssid, size_t len) {
    @autoreleasepool {
        CWInterface *wifi = interface_named(name);
        if (wifi == nil || !wifi.powerOn) return -1;
        NSData *current = wifi.ssidData;
        if (current == nil) return wifi.rssiValue != 0 ? -2 : 0;
        return [current isEqualToData:[NSData dataWithBytes:ssid length:len]];
    }
}

int note_wlan_rejoin(const char *name, const uint8_t *ssid, size_t len) {
    @autoreleasepool {
        CWInterface *wifi = interface_named(name);
        if (wifi == nil || !wifi.powerOn) return -1;
        NSData *target = [NSData dataWithBytes:ssid length:len];
        if (same_network(wifi, target)) return 0;

        NSError *error = nil;
        CWNetwork *network = [[wifi scanForNetworksWithSSID:target includeHidden:YES error:&error] anyObject];
        if (network == nil) return error_code(error);
        if (same_network(wifi, target)) return 0;
        NSString *password = nil;
        if ([network supportsSecurity:kCWSecurityEnterprise]
            || [network supportsSecurity:kCWSecurityWPA3Enterprise]) {
            SecIdentityRef identity = NULL;
            NSString *username = nil;
            CWKeychainCopyWiFiEAPIdentity(kCWKeychainDomainUser, target, &identity);
            CWKeychainFindWiFiEAPUsernameAndPassword(kCWKeychainDomainUser, target, &username, &password);
            BOOL joined = [wifi associateToEnterpriseNetwork:network identity:identity username:username password:password error:&error];
            if (identity != NULL) CFRelease(identity);
            return joined ? 0 : error_code(error);
        }
        if (![network supportsSecurity:kCWSecurityNone]
            && CWKeychainFindWiFiPassword(kCWKeychainDomainUser, target, &password) != errSecSuccess) {
            CWKeychainFindWiFiPassword(kCWKeychainDomainSystem, target, &password);
        }
        return [wifi associateToNetwork:network password:password error:&error] ? 0 : error_code(error);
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
        return manager.authorizationStatus == kCLAuthorizationStatusAuthorizedAlways;
    }
}
