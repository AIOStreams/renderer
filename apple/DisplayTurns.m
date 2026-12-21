#import "DisplayTurns.h"

#import <UIKit/UIKit.h>
#import <stdatomic.h>

static const int kIdleTurns = 60;

@implementation DisplayTurns {
  CADisplayLink *_link;
  dispatch_semaphore_t _turn;
  atomic_bool _isTurn, _isPaused;
  int _unused;
}

- (instancetype)init {
  self = [super init];
  _turn = dispatch_semaphore_create(0);
  _link = [CADisplayLink displayLinkWithTarget:self selector:@selector(tick)];
  float most = UIScreen.mainScreen.maximumFramesPerSecond;
  _link.preferredFrameRateRange = CAFrameRateRangeMake(60, most, most);
  [_link addToRunLoop:NSRunLoop.mainRunLoop forMode:NSRunLoopCommonModes];
  return self;
}

- (void)tick {
  if (!atomic_exchange(&_isTurn, true)) {
    _unused = 0;
    dispatch_semaphore_signal(_turn);
  } else if (++_unused > kIdleTurns) {
    atomic_store(&_isPaused, true);
    _link.paused = YES;
  }
}

// A turn that came while a frame was drawn counts, or every slow frame would wait for another.
- (void)wait {
  if (atomic_exchange(&_isPaused, false)) {
    dispatch_async(dispatch_get_main_queue(), ^{
      self->_unused = 0;
      self->_link.paused = NO;
    });
  }
  dispatch_semaphore_wait(_turn, dispatch_time(DISPATCH_TIME_NOW, 100 * NSEC_PER_MSEC));
  atomic_store(&_isTurn, false);
}

- (void)stop {
  [_link invalidate];
}

@end
