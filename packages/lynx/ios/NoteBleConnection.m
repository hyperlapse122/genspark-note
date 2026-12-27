// Adapted from plaud, copyright 2026 plaud contributors. Apache-2.0. See NOTICE.

#import "NoteBleConnection.h"

@implementation NoteBleConnection {
  void (^_onValue)(NSNumber *, NSData *);
  NSMapTable<CBCharacteristic *, NSNumber *> *_subscriptions;
  NoteBleReply _operation;
  NSUInteger _servicesToDiscover;
  CBCharacteristic *_reading;
  CBCharacteristic *_writing;
  NSData *_pendingWrite;
}

- (instancetype)initWithPeripheral:(CBPeripheral *)peripheral
                           onValue:(void (^)(NSNumber *, NSData *))onValue {
  if (self = [super init]) {
    _peripheral = peripheral;
    _onValue = [onValue copy];
    _subscriptions = [NSMapTable strongToStrongObjectsMapTable];
    peripheral.delegate = self;
  }
  return self;
}

- (void)run:(NSString *)method args:(NSArray *)args reply:(NoteBleReply)reply {
  if (!_isOpen || _operation) {
    reply(nil, @"Another operation is running");
    return;
  }
  _operation = [reply copy];
  if ([method isEqualToString:@"discover"]) {
    [_peripheral discoverServices:@[
      [CBUUID UUIDWithString:@"06068d0c-6b97-11ef-b864-0240ac120002"],
      [CBUUID UUIDWithString:@"180F"]
    ]];
    return;
  }
  CBCharacteristic *characteristic = [self characteristicOf:args];
  if (!characteristic) {
    [self finish:nil error:@"The device lacks a characteristic"];
  } else if ([method isEqualToString:@"write"]) {
    NSData *data = [[NSData alloc] initWithBase64EncodedString:args[3] options:0];
    if (!data || !(characteristic.properties & CBCharacteristicPropertyWriteWithoutResponse)) {
      [self finish:nil error:@"The device does not accept this write"];
      return;
    }
    _writing = characteristic;
    _pendingWrite = data;
    [self flushWrite];
  } else if ([method isEqualToString:@"read"]) {
    _reading = characteristic;
    [_peripheral readValueForCharacteristic:characteristic];
  } else if ([method isEqualToString:@"subscribe"]) {
    [_subscriptions setObject:args[3] forKey:characteristic];
    [_peripheral setNotifyValue:YES forCharacteristic:characteristic];
  } else if ([method isEqualToString:@"unsubscribe"]) {
    [_subscriptions removeObjectForKey:characteristic];
    [_peripheral setNotifyValue:NO forCharacteristic:characteristic];
  } else {
    [self finish:nil error:[@"Unknown method " stringByAppendingString:method]];
  }
}

- (void)failOpenCalls:(NSString *)error {
  NoteBleReply connectReply = _connectReply;
  _connectReply = nil;
  if (connectReply) connectReply(nil, error);
  [self finish:nil error:error];
}

- (void)finish:(id)value error:(NSString *)error {
  NoteBleReply reply = _operation;
  _operation = nil;
  _reading = nil;
  _writing = nil;
  _pendingWrite = nil;
  if (reply) reply(value, error);
}

- (CBUUID *)uuid:(NSString *)value {
  if ([value hasPrefix:@"0000"] && [value hasSuffix:@"-0000-1000-8000-00805f9b34fb"]) {
    value = [value substringWithRange:NSMakeRange(4, 4)];
  }
  return [CBUUID UUIDWithString:value];
}

- (CBCharacteristic *)characteristicOf:(NSArray *)args {
  CBUUID *serviceId = [self uuid:args[1]];
  CBUUID *characteristicId = [self uuid:args[2]];
  for (CBService *service in _peripheral.services) {
    if (![service.UUID isEqual:serviceId]) continue;
    for (CBCharacteristic *characteristic in service.characteristics) {
      if ([characteristic.UUID isEqual:characteristicId]) return characteristic;
    }
  }
  return nil;
}

#pragma mark - CBPeripheralDelegate

- (void)peripheral:(CBPeripheral *)peripheral didDiscoverServices:(NSError *)error {
  _servicesToDiscover = peripheral.services.count;
  if (error || _servicesToDiscover == 0) {
    [self finish:nil error:error.localizedDescription];
    return;
  }
  for (CBService *service in peripheral.services) {
    [peripheral discoverCharacteristics:nil forService:service];
  }
}

- (void)peripheral:(CBPeripheral *)peripheral
    didDiscoverCharacteristicsForService:(CBService *)service
                                   error:(NSError *)error {
  if (_servicesToDiscover == 0) return;
  if (--_servicesToDiscover == 0) [self finish:nil error:nil];
}

- (void)flushWrite {
  if (!_pendingWrite || !_peripheral.canSendWriteWithoutResponse) return;
  [_peripheral writeValue:_pendingWrite forCharacteristic:_writing type:CBCharacteristicWriteWithoutResponse];
  [self finish:nil error:nil];
}

- (void)peripheralIsReadyToSendWriteWithoutResponse:(CBPeripheral *)peripheral {
  [self flushWrite];
}

- (void)peripheral:(CBPeripheral *)peripheral
    didUpdateNotificationStateForCharacteristic:(CBCharacteristic *)characteristic
                                          error:(NSError *)error {
  [self finish:nil error:error.localizedDescription];
}

- (void)peripheral:(CBPeripheral *)peripheral
    didUpdateValueForCharacteristic:(CBCharacteristic *)characteristic
                              error:(NSError *)error {
  if (_reading == characteristic) {
    [self finish:[characteristic.value base64EncodedStringWithOptions:0] error:error.localizedDescription];
    return;
  }
  NSNumber *subscription = [_subscriptions objectForKey:characteristic];
  if (subscription && !error && characteristic.value) _onValue(subscription, characteristic.value);
}

@end
