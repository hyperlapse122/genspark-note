#import "ExampleFiles.h"

@implementation ExampleFiles

+ (NSString *)name {
  return @"ExampleFiles";
}

+ (NSDictionary<NSString *, NSString *> *)methodLookup {
  return @{@"save" : NSStringFromSelector(@selector(save:base64:callback:))};
}

- (void)save:(NSString *)name base64:(NSString *)base64 callback:(LynxCallbackBlock)callback {
  void (^reply)(NSString *, NSString *) = ^(NSString *error, NSString *path) {
    NSData *json = [NSJSONSerialization dataWithJSONObject:@{@"error": error, @"path": path}
                                                  options:0 error:nil];
    callback([[NSString alloc] initWithData:json encoding:NSUTF8StringEncoding]);
  };
  if ([name rangeOfString:@"^[a-zA-Z0-9_-][a-zA-Z0-9_.-]*$"
                  options:NSRegularExpressionSearch].location == NSNotFound) {
    reply(@"Invalid file name", @"");
    return;
  }
  NSData *bytes = [[NSData alloc] initWithBase64EncodedString:base64 options:0];
  NSURL *folder = [NSFileManager.defaultManager URLsForDirectory:NSDocumentDirectory
                                                       inDomains:NSUserDomainMask].firstObject;
  NSString *unique = [NSString stringWithFormat:@"%@-%@", NSUUID.UUID.UUIDString, name];
  NSURL *file = [folder URLByAppendingPathComponent:unique];
  NSError *error = nil;
  if ([bytes writeToURL:file options:NSDataWritingAtomic error:&error]) {
    reply(@"", unique);
  } else {
    reply(error.localizedDescription ?: @"Could not save the file", @"");
  }
}

@end
