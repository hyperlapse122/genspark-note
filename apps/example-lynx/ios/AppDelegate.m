// Adapted from plaud, copyright 2026 plaud contributors. Apache-2.0. See NOTICE.

#import <Lynx/LynxConfig.h>
#import <Lynx/LynxEnv.h>
#import <NoteBle/NoteBle.h>
#import <UIKit/UIKit.h>

#import "ExampleFiles.h"
#import "PageController.h"

@interface AppDelegate : UIResponder <UIApplicationDelegate>
@end

@implementation AppDelegate

- (BOOL)application:(UIApplication *)application
    didFinishLaunchingWithOptions:(NSDictionary<UIApplicationLaunchOptionsKey, id> *)options {
  LynxConfig *config = [[LynxConfig alloc] initWithProvider:nil];
  [config registerModule:NoteBle.class];
  [config registerModule:ExampleFiles.class];
  [[LynxEnv sharedInstance] prepareConfig:config];
  return YES;
}

@end

@interface SceneDelegate : UIResponder <UIWindowSceneDelegate>
@property(nonatomic, strong) UIWindow *window;
@end

@implementation SceneDelegate

- (void)scene:(UIScene *)scene
    willConnectToSession:(UISceneSession *)session
                 options:(UISceneConnectionOptions *)options {
  self.window = [[UIWindow alloc] initWithWindowScene:(UIWindowScene *)scene];
  self.window.rootViewController = [PageController new];
  [self.window makeKeyAndVisible];
}

@end

int main(int argc, char *argv[]) {
  @autoreleasepool {
    return UIApplicationMain(argc, argv, nil, NSStringFromClass(AppDelegate.class));
  }
}
