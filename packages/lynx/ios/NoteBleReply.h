// Adapted from plaud, copyright 2026 plaud contributors. Apache-2.0. See NOTICE.

#import <Foundation/Foundation.h>

NS_ASSUME_NONNULL_BEGIN

/// Answers one call from JavaScript. An error wins over a value.
typedef void (^NoteBleReply)(id _Nullable value, NSString *_Nullable error);

NS_ASSUME_NONNULL_END
