#import <UIKit/UIKit.h>

UITextContentType FieldContentType(NSString *autocomplete, NSString *kind);

#if !TARGET_OS_TV

/// `kind` as `renderer_edit` takes it.
typedef void (^FieldEdit)(int kind, uint32_t a, uint32_t b, NSString *text);

/// The page's focused field as iOS's keyboard and edit menu see it. Keyboards change a copy of its text at once, each
/// change goes to the page, and the page's account replaces the copy once the keyboard is quiet. It lies over the page
/// taking no touches, so its rects are the page's.
@interface FieldInput : UIView <UITextInput>
- (instancetype)initWithEdit:(FieldEdit)edit;
/// The field as `Field::to_json` in crates/browser has it, nil for none, with how many device pixels a point is.
- (void)takeField:(NSDictionary *)field scale:(CGFloat)scale;
/// Shows what can be done with the selection beside an area in points, or hides it given `CGRectNull`.
- (void)showMenuBeside:(CGRect)area;
@end

#endif
