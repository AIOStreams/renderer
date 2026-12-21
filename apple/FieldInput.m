#import "FieldInput.h"
#import "renderer.h"

UITextContentType FieldContentType(NSString *autocomplete, NSString *kind) {
  if ([autocomplete isEqual:@"off"]) return nil;
  if ([autocomplete containsString:@"username"]) return UITextContentTypeUsername;
  if ([autocomplete containsString:@"new-password"]) return UITextContentTypeNewPassword;
  if ([autocomplete containsString:@"one-time-code"]) return UITextContentTypeOneTimeCode;
  if ([autocomplete containsString:@"current-password"] || [kind isEqual:@"password"]) return UITextContentTypePassword;
  if ([autocomplete containsString:@"email"] || [kind isEqual:@"email"]) return UITextContentTypeEmailAddress;
  if ([autocomplete containsString:@"url"] || [kind isEqual:@"url"]) return UITextContentTypeURL;
  if ([autocomplete containsString:@"tel"] || [kind isEqual:@"tel"]) return UITextContentTypeTelephoneNumber;
  return nil;
}

#if !TARGET_OS_TV

/// How long the page's account of the field waits after the keyboard changed the copy, as the page may be behind.
static const NSTimeInterval kSettle = 0.3;

@interface FieldPosition : UITextPosition
@property(nonatomic, readonly) NSUInteger offset;
@end

@implementation FieldPosition
+ (instancetype)at:(NSUInteger)offset {
  FieldPosition *position = [self new];
  position->_offset = offset;
  return position;
}
@end

@interface FieldRange : UITextRange
@property(nonatomic, readonly) NSRange range;
@end

@implementation FieldRange {
  FieldPosition *_start, *_end;
}
+ (instancetype)of:(NSRange)range {
  FieldRange *own = [self new];
  own->_range = range;
  own->_start = [FieldPosition at:range.location];
  own->_end = [FieldPosition at:NSMaxRange(range)];
  return own;
}
- (UITextPosition *)start {
  return _start;
}
- (UITextPosition *)end {
  return _end;
}
- (BOOL)isEmpty {
  return _range.length == 0;
}
@end

@interface FieldSelectionRect : UITextSelectionRect
@end

@implementation FieldSelectionRect {
  CGRect _rect;
}
+ (instancetype)around:(CGRect)rect {
  FieldSelectionRect *own = [self new];
  own->_rect = rect;
  return own;
}
- (CGRect)rect {
  return _rect;
}
- (NSWritingDirection)writingDirection {
  return NSWritingDirectionLeftToRight;
}
- (BOOL)containsStart {
  return YES;
}
- (BOOL)containsEnd {
  return YES;
}
- (BOOL)isVertical {
  return NO;
}
@end

static NSRange between(NSInteger a, NSInteger b) {
  return NSMakeRange(MIN(a, b), labs(a - b));
}

/// In points, from `[left, top, width, height]` in device pixels.
static CGRect areaOf(NSArray<NSNumber *> *area, CGFloat scale) {
  if (![area isKindOfClass:NSArray.class] || area.count < 4) return CGRectZero;
  return CGRectMake(area[0].doubleValue / scale, area[1].doubleValue / scale, area[2].doubleValue / scale, area[3].doubleValue / scale);
}

@interface FieldInput () <UIEditMenuInteractionDelegate>
@end

@implementation FieldInput {
  FieldEdit _edit;
  NSDictionary *_field;
  NSMutableString *_text;
  NSRange _selected;
  /// What is being composed, `NSNotFound` without anything.
  NSRange _marked;
  NSTimeInterval _editedAt;
  /// Each UTF-16 unit's, in points.
  NSMutableArray<NSValue *> *_characters;
  CGRect _caret;
  UITextInputStringTokenizer *_tokenizer;
  UIEditMenuInteraction *_menu;
  CGRect _menuArea;
}

@synthesize inputDelegate = _inputDelegate;
@synthesize markedTextStyle = _markedTextStyle;
@synthesize keyboardType = _keyboardType;
@synthesize returnKeyType = _returnKeyType;
@synthesize autocapitalizationType = _autocapitalizationType;
@synthesize autocorrectionType = _autocorrectionType;
@synthesize spellCheckingType = _spellCheckingType;
@synthesize smartQuotesType = _smartQuotesType;
@synthesize smartDashesType = _smartDashesType;
@synthesize secureTextEntry = _secureTextEntry;
@synthesize textContentType = _textContentType;

- (instancetype)initWithEdit:(FieldEdit)edit {
  if (!(self = [super initWithFrame:CGRectZero])) return nil;
  _edit = edit;
  _text = [NSMutableString string];
  _marked = NSMakeRange(NSNotFound, 0);
  _characters = [NSMutableArray array];
  self.userInteractionEnabled = NO;
  self.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
  _tokenizer = [[UITextInputStringTokenizer alloc] initWithTextInput:self];
  _menu = [[UIEditMenuInteraction alloc] initWithDelegate:self];
  [self addInteraction:_menu];
  return self;
}

- (BOOL)canBecomeFirstResponder {
  return _field != nil;
}

- (void)takeField:(NSDictionary *)field scale:(CGFloat)scale {
  NSDictionary *last = _field;
  _field = field;
  if (!field) {
    [self showMenuBeside:CGRectNull];
    if (self.isFirstResponder) [self resignFirstResponder];
    return;
  }
  [_characters removeAllObjects];
  for (NSArray *area in field[@"characters"]) [_characters addObject:[NSValue valueWithCGRect:areaOf(area, scale)]];
  _caret = areaOf(field[@"caret"], scale);
  BOOL isOther = NO;
  for (NSString *name in @[ @"id", @"kind", @"mode", @"enter", @"autocomplete" ]) isOther |= ![last[name] isEqual:field[name]];
  if (isOther) {
    [self describe:field];
    [self copyField:field];
    if (self.isFirstResponder) [self reloadInputViews];
    return;
  }
  [NSObject cancelPreviousPerformRequestsWithTarget:self selector:@selector(takeLater) object:nil];
  if (NSDate.timeIntervalSinceReferenceDate - _editedAt < kSettle) {
    [self performSelector:@selector(takeLater) withObject:nil afterDelay:kSettle];
    return;
  }
  [self copyField:field];
}

- (void)takeLater {
  if (_field) [self copyField:_field];
}

- (void)copyField:(NSDictionary *)field {
  NSString *text = field[@"text"];
  NSRange selected = between([field[@"anchor"] integerValue], [field[@"focus"] integerValue]);
  NSArray<NSNumber *> *composing = field[@"composing"];
  NSRange marked = [composing isKindOfClass:NSArray.class] ? between(composing[0].integerValue, composing[1].integerValue)
                                                           : NSMakeRange(NSNotFound, 0);
  BOOL isRewritten = ![_text isEqualToString:text];
  BOOL isMoved = !NSEqualRanges(selected, _selected) || !NSEqualRanges(marked, _marked);
  if (isRewritten) [_inputDelegate textWillChange:self];
  if (isMoved) [_inputDelegate selectionWillChange:self];
  [_text setString:text];
  _selected = selected;
  _marked = marked;
  if (isMoved) [_inputDelegate selectionDidChange:self];
  if (isRewritten) [_inputDelegate textDidChange:self];
}

- (void)describe:(NSDictionary *)field {
  NSString *kind = field[@"kind"], *mode = field[@"mode"], *autocomplete = field[@"autocomplete"];
  NSString *enter = field[@"enter"], *capitalize = field[@"capitalize"];
  NSString *typed = mode.length ? mode : kind;
  NSDictionary *keyboards = @{
    @"email" : @(UIKeyboardTypeEmailAddress),
    @"url" : @(UIKeyboardTypeURL),
    @"tel" : @(UIKeyboardTypePhonePad),
    @"numeric" : @(UIKeyboardTypeNumberPad),
    @"decimal" : @(UIKeyboardTypeDecimalPad),
    @"number" : @(UIKeyboardTypeNumbersAndPunctuation),
    @"search" : @(UIKeyboardTypeWebSearch),
  };
  _keyboardType = [keyboards[typed] integerValue];
  NSDictionary *returns = @{
    @"go" : @(UIReturnKeyGo),
    @"search" : @(UIReturnKeySearch),
    @"send" : @(UIReturnKeySend),
    @"next" : @(UIReturnKeyNext),
    @"done" : @(UIReturnKeyDone),
  };
  _returnKeyType = [returns[enter.length ? enter : kind] integerValue];
  _secureTextEntry = [kind isEqual:@"password"];
  _textContentType = FieldContentType(autocomplete, kind);
  // Addresses, names and codes aren't words.
  BOOL isWords = !_secureTextEntry && ![@[ @"email", @"url", @"tel", @"numeric", @"decimal", @"number" ] containsObject:typed] &&
                 ![_textContentType isEqual:UITextContentTypeUsername];
  _autocorrectionType = isWords ? UITextAutocorrectionTypeDefault : UITextAutocorrectionTypeNo;
  _spellCheckingType = isWords ? UITextSpellCheckingTypeDefault : UITextSpellCheckingTypeNo;
  _smartQuotesType = isWords ? UITextSmartQuotesTypeDefault : UITextSmartQuotesTypeNo;
  _smartDashesType = isWords ? UITextSmartDashesTypeDefault : UITextSmartDashesTypeNo;
  NSDictionary *capitals = @{
    @"none" : @(UITextAutocapitalizationTypeNone),
    @"off" : @(UITextAutocapitalizationTypeNone),
    @"characters" : @(UITextAutocapitalizationTypeAllCharacters),
    @"words" : @(UITextAutocapitalizationTypeWords),
    @"sentences" : @(UITextAutocapitalizationTypeSentences),
    @"on" : @(UITextAutocapitalizationTypeSentences),
  };
  NSNumber *capital = capitals[capitalize];
  _autocapitalizationType = capital ? capital.integerValue : isWords ? UITextAutocapitalizationTypeSentences : UITextAutocapitalizationTypeNone;
}

- (void)send:(int)kind a:(NSUInteger)a b:(NSUInteger)b text:(NSString *)text {
  _editedAt = NSDate.timeIntervalSinceReferenceDate;
  _edit(kind, (uint32_t)a, (uint32_t)b, text ?: @"");
}

- (NSRange)clamped:(NSRange)range {
  NSUInteger start = MIN(range.location, _text.length);
  return NSMakeRange(start, MIN(range.length, _text.length - start));
}

- (NSUInteger)offsetOf:(UITextPosition *)position {
  return MIN([(FieldPosition *)position offset], _text.length);
}

- (BOOL)hasText {
  return _text.length > 0;
}

- (void)insertText:(NSString *)text {
  // A single line's return is the keyboard's action key.
  if ([text isEqual:@"\n"] && ![_field[@"kind"] isEqual:@"textarea"]) return [self send:RENDERER_ACTION a:0 b:0 text:nil];
  NSRange range = _marked.location != NSNotFound ? _marked : _selected;
  [_text replaceCharactersInRange:range withString:text];
  _selected = NSMakeRange(range.location + text.length, 0);
  _marked = NSMakeRange(NSNotFound, 0);
  [self send:RENDERER_INSERT a:0 b:0 text:text];
}

- (void)deleteBackward {
  NSRange range = _selected;
  if (range.length) {
    [_text deleteCharactersInRange:range];
    _selected = NSMakeRange(range.location, 0);
    return [self send:RENDERER_REPLACE a:range.location b:NSMaxRange(range) text:nil];
  }
  if (range.location == 0) return;
  range = [_text rangeOfComposedCharacterSequenceAtIndex:range.location - 1];
  [_text deleteCharactersInRange:range];
  _selected = NSMakeRange(range.location, 0);
  [self send:RENDERER_DELETE_AROUND a:range.length b:0 text:nil];
}

- (NSString *)textInRange:(UITextRange *)range {
  return [_text substringWithRange:[self clamped:[(FieldRange *)range range]]];
}

- (void)replaceRange:(UITextRange *)range withText:(NSString *)text {
  NSRange replaced = [self clamped:[(FieldRange *)range range]];
  [_text replaceCharactersInRange:replaced withString:text];
  _selected = NSMakeRange(replaced.location + text.length, 0);
  [self send:RENDERER_REPLACE a:replaced.location b:NSMaxRange(replaced) text:text];
}

- (UITextRange *)selectedTextRange {
  return [FieldRange of:_selected];
}

- (void)setSelectedTextRange:(UITextRange *)range {
  _selected = [self clamped:[(FieldRange *)range range]];
  [self send:RENDERER_SELECT a:_selected.location b:NSMaxRange(_selected) text:nil];
}

- (UITextRange *)markedTextRange {
  return _marked.location == NSNotFound ? nil : [FieldRange of:_marked];
}

- (void)setMarkedText:(NSString *)text selectedRange:(NSRange)inside {
  text = text ?: @"";
  NSRange range = _marked.location != NSNotFound ? _marked : _selected;
  [_text replaceCharactersInRange:range withString:text];
  _marked = text.length ? NSMakeRange(range.location, text.length) : NSMakeRange(NSNotFound, 0);
  _selected = NSMakeRange(range.location + MIN(inside.location, text.length), 0);
  [self send:RENDERER_COMPOSE a:MIN(inside.location, text.length) b:0 text:text];
}

- (void)unmarkText {
  if (_marked.location == NSNotFound) return;
  _selected = NSMakeRange(NSMaxRange(_marked), 0);
  _marked = NSMakeRange(NSNotFound, 0);
  [self send:RENDERER_END_COMPOSE a:0 b:0 text:nil];
}

- (UITextPosition *)beginningOfDocument {
  return [FieldPosition at:0];
}

- (UITextPosition *)endOfDocument {
  return [FieldPosition at:_text.length];
}

- (UITextRange *)textRangeFromPosition:(UITextPosition *)from toPosition:(UITextPosition *)to {
  return [FieldRange of:between([self offsetOf:from], [self offsetOf:to])];
}

- (UITextPosition *)positionFromPosition:(UITextPosition *)position offset:(NSInteger)offset {
  NSInteger at = (NSInteger)[self offsetOf:position] + offset;
  return at < 0 || at > (NSInteger)_text.length ? nil : [FieldPosition at:at];
}

- (UITextPosition *)positionFromPosition:(UITextPosition *)position inDirection:(UITextLayoutDirection)direction offset:(NSInteger)offset {
  switch (direction) {
    case UITextLayoutDirectionRight:
      return [self positionFromPosition:position offset:offset];
    case UITextLayoutDirectionLeft:
      return [self positionFromPosition:position offset:-offset];
    case UITextLayoutDirectionUp:
      return [self lineOf:position by:-offset];
    case UITextLayoutDirectionDown:
      return [self lineOf:position by:offset];
  }
  return nil;
}

/// The position as far along another line.
- (UITextPosition *)lineOf:(UITextPosition *)position by:(NSInteger)lines {
  CGRect caret = [self caretRectForPosition:position];
  CGPoint point = CGPointMake(CGRectGetMidX(caret), CGRectGetMidY(caret) + lines * caret.size.height);
  return [self closestPositionToPoint:point];
}

- (NSComparisonResult)comparePosition:(UITextPosition *)position toPosition:(UITextPosition *)other {
  NSUInteger a = [self offsetOf:position], b = [self offsetOf:other];
  return a < b ? NSOrderedAscending : a > b ? NSOrderedDescending : NSOrderedSame;
}

- (NSInteger)offsetFromPosition:(UITextPosition *)from toPosition:(UITextPosition *)to {
  return (NSInteger)[self offsetOf:to] - (NSInteger)[self offsetOf:from];
}

- (id<UITextInputTokenizer>)tokenizer {
  return _tokenizer;
}

- (UITextPosition *)positionWithinRange:(UITextRange *)range farthestInDirection:(UITextLayoutDirection)direction {
  BOOL isBack = direction == UITextLayoutDirectionLeft || direction == UITextLayoutDirectionUp;
  return isBack ? range.start : range.end;
}

- (UITextRange *)characterRangeByExtendingPosition:(UITextPosition *)position inDirection:(UITextLayoutDirection)direction {
  NSUInteger at = [self offsetOf:position];
  BOOL isBack = direction == UITextLayoutDirectionLeft || direction == UITextLayoutDirectionUp;
  if (isBack) return at ? [FieldRange of:[_text rangeOfComposedCharacterSequenceAtIndex:at - 1]] : [FieldRange of:NSMakeRange(0, 0)];
  return at < _text.length ? [FieldRange of:[_text rangeOfComposedCharacterSequenceAtIndex:at]] : [FieldRange of:NSMakeRange(at, 0)];
}

- (NSWritingDirection)baseWritingDirectionForPosition:(UITextPosition *)position inDirection:(UITextStorageDirection)direction {
  return NSWritingDirectionNatural;
}

- (void)setBaseWritingDirection:(NSWritingDirection)writingDirection forRange:(UITextRange *)range {
}

- (CGRect)boxOf:(NSUInteger)offset {
  return _characters[offset].CGRectValue;
}

- (CGRect)caretRectForPosition:(UITextPosition *)position {
  NSUInteger at = [self offsetOf:position];
  if (at < _characters.count) {
    CGRect box = [self boxOf:at];
    return CGRectMake(box.origin.x, box.origin.y, 2, box.size.height);
  }
  if (at > 0 && at - 1 < _characters.count) {
    CGRect box = [self boxOf:at - 1];
    return CGRectMake(CGRectGetMaxX(box), box.origin.y, 2, box.size.height);
  }
  return _caret;
}

- (CGRect)firstRectForRange:(UITextRange *)range {
  NSRange chosen = [self clamped:[(FieldRange *)range range]];
  CGRect around = CGRectNull;
  for (NSUInteger at = chosen.location; at < NSMaxRange(chosen) && at < _characters.count; at++) {
    CGRect box = [self boxOf:at];
    // Only the first line's.
    if (!CGRectIsNull(around) && fabs(box.origin.y - around.origin.y) > 1) break;
    around = CGRectUnion(around, box);
  }
  return CGRectIsNull(around) ? [self caretRectForPosition:range.start] : around;
}

- (NSArray<UITextSelectionRect *> *)selectionRectsForRange:(UITextRange *)range {
  return @[ [FieldSelectionRect around:[self firstRectForRange:range]] ];
}

- (UITextPosition *)closestPositionToPoint:(CGPoint)point {
  NSUInteger best = _text.length;
  CGFloat nearest = CGFLOAT_MAX;
  for (NSUInteger at = 0; at < _characters.count; at++) {
    CGRect box = [self boxOf:at];
    CGFloat down = fabs(CGRectGetMidY(box) - point.y), across = fabs(CGRectGetMidX(box) - point.x);
    CGFloat distance = down * 1000 + across;
    if (distance < nearest) {
      nearest = distance;
      best = point.x < CGRectGetMidX(box) ? at : at + 1;
    }
  }
  return [FieldPosition at:MIN(best, _text.length)];
}

- (UITextPosition *)closestPositionToPoint:(CGPoint)point withinRange:(UITextRange *)range {
  NSRange within = [(FieldRange *)range range];
  NSUInteger at = [self offsetOf:[self closestPositionToPoint:point]];
  return [FieldPosition at:MIN(MAX(at, within.location), NSMaxRange(within))];
}

- (UITextRange *)characterRangeAtPoint:(CGPoint)point {
  return [self characterRangeByExtendingPosition:[self closestPositionToPoint:point] inDirection:UITextLayoutDirectionRight];
}

- (BOOL)canPerformAction:(SEL)action withSender:(id)sender {
  BOOL isSelected = _selected.length > 0 && !_secureTextEntry;
  if (action == @selector(copy:) || action == @selector(cut:)) return isSelected;
  if (action == @selector(paste:)) return UIPasteboard.generalPasteboard.hasStrings;
  if (action == @selector(selectAll:)) return _text.length > 0 && _selected.length < _text.length;
  return NO;
}

- (void)copy:(id)sender {
  [self send:RENDERER_COPY_SELECTION a:0 b:0 text:nil];
}

- (void)cut:(id)sender {
  [self send:RENDERER_CUT a:0 b:0 text:nil];
}

- (void)paste:(id)sender {
  // Read in answer to the person's own choice, which iOS lets past without asking.
  NSString *text = UIPasteboard.generalPasteboard.string;
  if (text.length) [self send:RENDERER_PASTE_TEXT a:0 b:0 text:text];
}

- (void)selectAll:(id)sender {
  [self send:RENDERER_SELECT_ALL a:0 b:0 text:nil];
}

- (void)showMenuBeside:(CGRect)area {
  if (CGRectIsNull(area)) return [_menu dismissMenu];
  _menuArea = area;
  CGPoint top = CGPointMake(CGRectGetMidX(area), CGRectGetMinY(area));
  [_menu presentEditMenuWithConfiguration:[UIEditMenuConfiguration configurationWithIdentifier:nil sourcePoint:top]];
}

- (UIMenu *)editMenuInteraction:(UIEditMenuInteraction *)interaction
           menuForConfiguration:(UIEditMenuConfiguration *)configuration
               suggestedActions:(NSArray<UIMenuElement *> *)suggestedActions {
  return [UIMenu menuWithChildren:suggestedActions];
}

- (CGRect)editMenuInteraction:(UIEditMenuInteraction *)interaction targetRectForConfiguration:(UIEditMenuConfiguration *)configuration {
  return _menuArea;
}

@end

#endif
