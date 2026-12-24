#import <Foundation/Foundation.h>

/// Has the thread that draws take turns with the display, which showing a frame doesn't wait for.
@interface DisplayTurns : NSObject
/// In Hz.
@property(nonatomic, readonly) float refreshRate;
- (instancetype)initWithChange:(void (^)(float refreshRate))onChange;
- (void)wait;
/// The display keeps this alive until then.
- (void)stop;
@end
