#import <UIKit/UIKit.h>

NS_ASSUME_NONNULL_BEGIN

@protocol RendererViewListener <NSObject>
- (void)rendererDidReceiveMessage:(NSString *)message;
- (void)rendererDidOpenLink:(NSString *)link;
/// The page can't be shown, now or any more.
- (void)rendererDidFail:(NSString *)reason;
@end

/// Shows a web app's page. The listener is called on the main thread.
@interface RendererView : UIView
@property(nonatomic, weak) id<RendererViewListener> listener;
/// Lets Safari's Web Inspector reach the page's scripts. Set before it starts.
@property(nonatomic, getter=isInspectable) BOOL inspectable;
/// Whether what the page leaves unpainted shows what is beneath the view.
@property(nonatomic, getter=isSeeThrough) BOOL seeThrough;

/// Logs to `renderer.log` in `folder` before any page starts, keeping the run before's beside it. Where a fatal signal
/// or a panic ended that run, returns its report as the apps' `crash-report` message has it.
+ (nullable NSDictionary<NSString *, id> *)logToFolder:(NSString *)folder;

- (void)startFolder:(NSString *)folder address:(NSString *)address port:(NSString *)port startScript:(NSString *)startScript;
- (void)send:(NSString *)message;
/// Cuts a hole in the page for what is beneath it, in points, or fills it in again for a null rect.
- (void)cut:(CGRect)hole topRadius:(CGFloat)topRadius bottomRadius:(CGFloat)bottomRadius;
- (void)stop;

/// Whether the page takes a press.
- (BOOL)take:(UIPress *)press isDown:(BOOL)isDown;
@end

NS_ASSUME_NONNULL_END
