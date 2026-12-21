#import "FocusGrid.h"

static const NSInteger kRows = 200, kAcross = 200;
static const CGFloat kWidth = 250, kHeight = 375, kGapAcross = 40, kGapDown = 100;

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

@implementation FocusGrid {
  NSIndexPath *_at;
  NSTimer *_rest;
}

static NSIndexPath *middle(void) {
  return [NSIndexPath indexPathForItem:(kRows / 2) * kAcross + kAcross / 2 inSection:0];
}

- (instancetype)initWithFrame:(CGRect)frame {
  if (!(self = [super initWithFrame:frame collectionViewLayout:[PosterLayout new]])) return nil;
  self.backgroundColor = UIColor.clearColor;
  self.remembersLastFocusedIndexPath = NO;
  self.dataSource = self;
  self.delegate = self;
  [self registerClass:UICollectionViewCell.class forCellWithReuseIdentifier:@"cell"];
  return self;
}

- (void)didMoveToWindow {
  [super didMoveToWindow];
  if (!self.window) return;
  [self layoutIfNeeded];
  [self scrollToMiddle];
}

- (void)scrollToMiddle {
  [self scrollToItemAtIndexPath:middle()
               atScrollPosition:UICollectionViewScrollPositionCenteredVertically | UICollectionViewScrollPositionCenteredHorizontally
                       animated:NO];
}

// A move the app makes has no heading, so the page hears nothing of it.
- (void)rested {
  NSInteger row = _at.item / kAcross, column = _at.item % kAcross;
  if (!_at || (labs(row - kRows / 2) < 20 && labs(column - kAcross / 2) < 20)) return;
  [self scrollToMiddle];
  [self setNeedsFocusUpdate];
  [self updateFocusIfNeeded];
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
  if (context.focusHeading) self.onStep(context.focusHeading);
  [_rest invalidate];
  __weak FocusGrid *weakSelf = self;
  _rest = [NSTimer scheduledTimerWithTimeInterval:1.5 repeats:NO block:^(NSTimer *t) {
    [weakSelf rested];
  }];
}

@end
