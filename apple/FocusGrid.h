#import <UIKit/UIKit.h>

/// Turns tvOS's focus moves into steps for a page that keeps its own focus: tvOS moves focus through an invisible grid
/// of poster-sized cells over the page as it would through an app's posters. Focus goes back to the middle once the
/// remote rests.
@interface FocusGrid : UIView
@property(nonatomic, copy) void (^onStep)(UIFocusHeading heading);
@property(nonatomic, getter=isQuiet) BOOL quiet;
- (instancetype)initWithFrame:(CGRect)frame;
@end
