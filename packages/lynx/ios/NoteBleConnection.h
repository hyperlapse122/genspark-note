// Adapted from plaud, copyright 2026 plaud contributors. Apache-2.0. See NOTICE.

#import <CoreBluetooth/CoreBluetooth.h>

#import "NoteBleReply.h"

NS_ASSUME_NONNULL_BEGIN

/// The operations of one connected device, one at a time. All calls belong to the queue of the central manager.
@interface NoteBleConnection : NSObject <CBPeripheralDelegate>

@property(nonatomic, readonly) CBPeripheral *peripheral;
@property(nonatomic) BOOL isOpen;
@property(nonatomic, copy, nullable) NoteBleReply connectReply;
@property(nonatomic, copy, nullable) NoteBleReply disconnectReply;

- (instancetype)initWithPeripheral:(CBPeripheral *)peripheral
                           onValue:(void (^)(NSNumber *subscription, NSData *data))onValue;
- (void)run:(NSString *)method args:(NSArray *)args reply:(NoteBleReply)reply;
- (void)failOpenCalls:(NSString *)error;

@end

NS_ASSUME_NONNULL_END
