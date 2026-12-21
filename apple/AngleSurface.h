#import <QuartzCore/QuartzCore.h>

/// OpenGL ES through ANGLE on Metal. All but `initWithLayer:` is called on the thread that draws.
@interface AngleSurface : NSObject
- (instancetype)initWithLayer:(CAMetalLayer *)layer;
/// Null once its context is current, or what went wrong.
- (const char *)attach;
- (void)detach;
- (void)swap;
- (const void *)functionNamed:(const char *)name;
@end
