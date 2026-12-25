#import "FocusGrid.h"

static const NSInteger kRows = 200, kAcross = 200;
static const CGFloat kWidth = 250, kHeight = 375, kGapAcross = 40, kGapDown = 100;
static const NSTimeInterval kStepEvery = 0.04, kStill = 0.6;
static const NSInteger kMostBehind = 8;

@interface PosterLayout : UICollectionViewLayout
@end

@implementation PosterLayout

// UIKit's cache of the cells otherwise throws in some focus searches.
- (BOOL)shouldInvalidateLayoutForBoundsChange:(CGRect)bounds {
  return YES;
}

- (CGSize)collectionViewContentSize {
  return CGSizeMake(kAcross * (kWidth + kGapAcross), kRows * (kHeight + kGapDown));
}

- (UICollectionViewLayoutAttributes *)layoutAttributesForItemAtIndexPath:(NSIndexPath *)path {
  UICollectionViewLayoutAttributes *cell = [UICollectionViewLayoutAttributes layoutAttributesForCellWithIndexPath:path];
  NSInteger row = path.item / kAcross, column = path.item % kAcross;
  cell.frame = CGRectMake(column * (kWidth + kGapAcross), row * (kHeight + kGapDown), kWidth, kHeight);
  return cell;
}

- (NSArray<UICollectionViewLayoutAttributes *> *)layoutAttributesForElementsInRect:(CGRect)rect {
  NSInteger left = MAX(0, (NSInteger)floor(CGRectGetMinX(rect) / (kWidth + kGapAcross)));
  NSInteger right = MIN(kAcross - 1, (NSInteger)floor(CGRectGetMaxX(rect) / (kWidth + kGapAcross)));
  NSInteger top = MAX(0, (NSInteger)floor(CGRectGetMinY(rect) / (kHeight + kGapDown)));
  NSInteger bottom = MIN(kRows - 1, (NSInteger)floor(CGRectGetMaxY(rect) / (kHeight + kGapDown)));
  NSMutableArray *cells = [NSMutableArray array];
  for (NSInteger row = top; row <= bottom; row++)
    for (NSInteger column = left; column <= right; column++)
      [cells addObject:[self layoutAttributesForItemAtIndexPath:[NSIndexPath indexPathForItem:row * kAcross + column inSection:0]]];
  return cells;
}

@end

@interface FocusGrid () <UICollectionViewDataSource, UICollectionViewDelegate>
@end

/*
 * Quick swipes turn on tvOS's fast scrolling: a bar takes focus from the cells and scrolls the posters itself, for a
 * couple of seconds after the remote rests. The rows it passes are the page's steps, and new posters end it.
 */
@implementation FocusGrid {
  UICollectionView *_posters;
  NSIndexPath *_at;
  NSTimer *_rest;
  NSInteger _toldRow, _toldColumn;
  NSTimer *_follow;
  CGPoint _seen;
  NSTimeInterval _seenAt;
  NSInteger _held;
}

static NSIndexPath *middle(void) {
  return [NSIndexPath indexPathForItem:(kRows / 2) * kAcross + kAcross / 2 inSection:0];
}

static NSInteger rowOf(CGRect shown) {
  return (NSInteger)floor(CGRectGetMidY(shown) / (kHeight + kGapDown));
}

static NSInteger columnOf(CGRect shown) {
  return (NSInteger)floor(CGRectGetMidX(shown) / (kWidth + kGapAcross));
}

- (instancetype)initWithFrame:(CGRect)frame {
  if (!(self = [super initWithFrame:frame])) return nil;
  [self addPosters];
  return self;
}

- (void)addPosters {
  UICollectionView *old = _posters;
  _posters = [[UICollectionView alloc] initWithFrame:self.bounds collectionViewLayout:[PosterLayout new]];
  _posters.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
  _posters.backgroundColor = UIColor.clearColor;
  // Draws nothing, the fast-scroll bar included.
  _posters.layer.mask = [CALayer layer];
  _posters.remembersLastFocusedIndexPath = NO;
  _posters.dataSource = self;
  _posters.delegate = self;
  [_posters registerClass:UICollectionViewCell.class forCellWithReuseIdentifier:@"cell"];
  [self addSubview:_posters];
  [old removeFromSuperview];
  if (self.window) [self scrollToMiddle];
}

- (void)didMoveToWindow {
  [super didMoveToWindow];
  if (self.window) [self scrollToMiddle];
}

- (void)scrollToMiddle {
  [_posters layoutIfNeeded];
  [_posters scrollToItemAtIndexPath:middle()
                   atScrollPosition:UICollectionViewScrollPositionCenteredVertically | UICollectionViewScrollPositionCenteredHorizontally
                           animated:NO];
}

- (NSArray<id<UIFocusEnvironment>> *)preferredFocusEnvironments {
  return @[ _posters ];
}

#if TARGET_OS_TV
- (UIFocusSoundIdentifier)soundIdentifierForFocusUpdateInContext:(UIFocusUpdateContext *)context {
  return _quiet ? UIFocusSoundIdentifierNone : UIFocusSoundIdentifierDefault;
}
#endif

// A move the app makes has no heading, so the page hears nothing of it.
- (void)rested {
  NSInteger row = _at.item / kAcross, column = _at.item % kAcross;
  if (!_at || (labs(row - kRows / 2) < 20 && labs(column - kAcross / 2) < 20)) return;
  [self scrollToMiddle];
  [self setNeedsFocusUpdate];
  [self updateFocusIfNeeded];
}

- (BOOL)isBar:(UIView *)view {
  return view && view != _posters && [view isDescendantOfView:_posters] && ![view isKindOfClass:UICollectionViewCell.class];
}

- (void)didUpdateFocusInContext:(UIFocusUpdateContext *)context withAnimationCoordinator:(UIFocusAnimationCoordinator *)coordinator {
  [super didUpdateFocusInContext:context withAnimationCoordinator:coordinator];
  BOOL isFast = [self isBar:context.nextFocusedView];
  if (isFast == (_follow != nil)) return;
  [_follow invalidate];
  _follow = nil;
  if (!isFast) return;
  [_rest invalidate];
  CGRect shown = self.shown;
  _toldRow = rowOf(shown);
  _toldColumn = columnOf(shown);
  _seen = shown.origin;
  _seenAt = NSProcessInfo.processInfo.systemUptime;
  __weak FocusGrid *weakSelf = self;
  _follow = [NSTimer timerWithTimeInterval:kStepEvery repeats:YES block:^(NSTimer *t) {
    FocusGrid *grid = weakSelf;
    if (grid) [grid follow];
    else [t invalidate];
  }];
  [NSRunLoop.mainRunLoop addTimer:_follow forMode:NSRunLoopCommonModes];
}

- (CGRect)shown {
  CALayer *layer = _posters.layer.presentationLayer;
  return layer ? layer.bounds : _posters.bounds;
}

- (void)follow {
  CGRect shown = self.shown;
  NSTimeInterval now = NSProcessInfo.processInfo.systemUptime;
  if (fabs(shown.origin.x - _seen.x) > 1 || fabs(shown.origin.y - _seen.y) > 1) {
    _seen = shown.origin;
    _seenAt = now;
  }
  NSInteger row = rowOf(shown), column = columnOf(shown);
  _toldRow = MAX(row - kMostBehind, MIN(row + kMostBehind, _toldRow));
  _toldColumn = MAX(column - kMostBehind, MIN(column + kMostBehind, _toldColumn));
  NSInteger down = row - _toldRow, across = column - _toldColumn;
  if (labs(down) >= labs(across) && down) {
    _toldRow += down > 0 ? 1 : -1;
    self.onStep(down > 0 ? UIFocusHeadingDown : UIFocusHeadingUp);
  } else if (across) {
    _toldColumn += across > 0 ? 1 : -1;
    self.onStep(across > 0 ? UIFocusHeadingRight : UIFocusHeadingLeft);
  } else if (_held <= 0 && now - _seenAt >= kStill) {
    // Not while a button is down, whose end would go to the old posters and never reach the page.
    [_follow invalidate];
    _follow = nil;
    [self addPosters];
    [self setNeedsFocusUpdate];
    [self updateFocusIfNeeded];
  }
}

- (void)pressesBegan:(NSSet<UIPress *> *)presses withEvent:(UIPressesEvent *)event {
  _held += presses.count;
  [super pressesBegan:presses withEvent:event];
}

- (void)pressesEnded:(NSSet<UIPress *> *)presses withEvent:(UIPressesEvent *)event {
  _held -= presses.count;
  [super pressesEnded:presses withEvent:event];
}

- (void)pressesCancelled:(NSSet<UIPress *> *)presses withEvent:(UIPressesEvent *)event {
  _held -= presses.count;
  [super pressesCancelled:presses withEvent:event];
}

- (NSInteger)collectionView:(UICollectionView *)view numberOfItemsInSection:(NSInteger)section {
  return kRows * kAcross;
}

- (UICollectionViewCell *)collectionView:(UICollectionView *)view cellForItemAtIndexPath:(NSIndexPath *)path {
  return [view dequeueReusableCellWithReuseIdentifier:@"cell" forIndexPath:path];
}

- (NSIndexPath *)indexPathForPreferredFocusedViewInCollectionView:(UICollectionView *)view {
  return middle();
}

- (void)collectionView:(UICollectionView *)view didUpdateFocusInContext:(UICollectionViewFocusUpdateContext *)context
    withAnimationCoordinator:(UIFocusAnimationCoordinator *)coordinator {
  if (!context.nextFocusedIndexPath) return;
  _at = context.nextFocusedIndexPath;
  // Landing from the bar is no step: the page has followed it.
  if (context.focusHeading && ![self isBar:context.previouslyFocusedView]) self.onStep(context.focusHeading);
  [_rest invalidate];
  __weak FocusGrid *weakSelf = self;
  _rest = [NSTimer scheduledTimerWithTimeInterval:1.5 repeats:NO block:^(NSTimer *t) {
    [weakSelf rested];
  }];
}

@end
