@import Cocoa;
@import QuartzCore;
@import CoreGraphics;

#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>

typedef struct {
    double x;
    double y;
    double w;
    double h;
} SfOverlayRect;

@interface SfOverlayWindow : NSWindow
@end

@implementation SfOverlayWindow
- (BOOL)canBecomeKeyWindow {
    return NO;
}

- (BOOL)canBecomeMainWindow {
    return NO;
}

- (NSRect)constrainFrameRect:(NSRect)frameRect toScreen:(NSScreen *)screen {
    (void)screen;
    return frameRect;
}
@end

@interface SfOverlayAppDelegate : NSObject <NSApplicationDelegate>
@end

static _Atomic bool g_should_quit = false;
static BOOL g_app_running = NO;
static SfOverlayWindow *g_window = nil;
static SfOverlayAppDelegate *g_delegate = nil;
static CAShapeLayer *g_border_layer = nil;
static CAShapeLayer *g_window_layer = nil;
static CAShapeLayer *g_target_layer = nil;
static CALayer *g_pill_layer = nil;
static CATextLayer *g_pill_text = nil;

static void sf_stop_app_on_main(void) {
    if (g_window != nil) {
        [g_window orderOut:nil];
    }
    if (g_app_running && NSApp != nil) {
        [NSApp stop:nil];
        NSEvent *wakeup = [NSEvent otherEventWithType:NSEventTypeApplicationDefined
                                             location:NSZeroPoint
                                        modifierFlags:0
                                            timestamp:0
                                         windowNumber:0
                                              context:nil
                                              subtype:0
                                                data1:0
                                                data2:0];
        if (wakeup != nil) {
            [NSApp postEvent:wakeup atStart:YES];
        }
    }
}

@implementation SfOverlayAppDelegate
- (void)applicationDidFinishLaunching:(NSNotification *)notification {
    (void)notification;
    if (atomic_load(&g_should_quit)) {
        sf_stop_app_on_main();
    }
}
@end

static NSColor *sf_phase_color(uint8_t phase) {
    switch (phase) {
        case 0:
            return [NSColor colorWithSRGBRed:0xE9 / 255.0 green:0xC4 / 255.0 blue:0x6A / 255.0 alpha:1.0];
        case 1:
            return [NSColor colorWithSRGBRed:0xE9 / 255.0 green:0xC4 / 255.0 blue:0x6A / 255.0 alpha:1.0];
        case 2:
            return [NSColor colorWithSRGBRed:0x34 / 255.0 green:0xD3 / 255.0 blue:0x99 / 255.0 alpha:1.0];
        case 3:
            return [NSColor colorWithSRGBRed:0xF2 / 255.0 green:0xA9 / 255.0 blue:0x00 / 255.0 alpha:1.0];
        case 4:
            return [NSColor colorWithSRGBRed:0xFF / 255.0 green:0x4F / 255.0 blue:0x2B / 255.0 alpha:1.0];
        case 5:
            return [NSColor colorWithSRGBRed:0x22 / 255.0 green:0xC5 / 255.0 blue:0x5E / 255.0 alpha:1.0];
        case 6:
            return [NSColor colorWithSRGBRed:0xF4 / 255.0 green:0x3F / 255.0 blue:0x5E / 255.0 alpha:1.0];
        default:
            return [NSColor colorWithSRGBRed:0x38 / 255.0 green:0xBD / 255.0 blue:0xF8 / 255.0 alpha:1.0];
    }
}

static CGFloat sf_primary_screen_height(void) {
    NSArray<NSScreen *> *screens = [NSScreen screens];
    if (screens.count > 0) {
        return screens[0].frame.size.height;
    }
    NSScreen *mainScreen = [NSScreen mainScreen];
    return mainScreen != nil ? mainScreen.frame.size.height : 0.0;
}

static NSScreen *sf_find_screen_for_appkit_rect(NSRect rect) {
    NSArray<NSScreen *> *screens = [NSScreen screens];
    if (screens.count == 0) {
        return [NSScreen mainScreen];
    }
    NSPoint center = NSMakePoint(NSMidX(rect), NSMidY(rect));
    for (NSScreen *screen in screens) {
        if (NSPointInRect(center, screen.frame)) {
            return screen;
        }
    }
    NSScreen *best = screens[0];
    CGFloat bestArea = -1.0;
    for (NSScreen *screen in screens) {
        NSRect overlap = NSIntersectionRect(rect, screen.frame);
        CGFloat area = overlap.size.width * overlap.size.height;
        if (area > bestArea) {
            bestArea = area;
            best = screen;
        }
    }
    return best;
}

static NSRect sf_cg_to_appkit_rect(SfOverlayRect rect, CGFloat primaryHeight) {
    return NSMakeRect(rect.x, primaryHeight - (rect.y + rect.h), rect.w, rect.h);
}

static CGRect sf_cg_to_window_local_rect(SfOverlayRect rect, SfOverlayRect display) {
    CGFloat localX = rect.x - display.x;
    CGFloat localTopY = rect.y - display.y;
    CGFloat localY = display.h - (localTopY + rect.h);
    return CGRectMake(localX, localY, rect.w, rect.h);
}

static CGPathRef sf_create_rounded_rect_path(CGRect rect, CGFloat radius) {
    CGFloat maxR = MIN(rect.size.width, rect.size.height) * 0.5;
    CGFloat clampedR = MAX(0.0, MIN(radius, maxR));
    return CGPathCreateWithRoundedRect(rect, clampedR, clampedR, NULL);
}

static void sf_ensure_breathing_animation(void) {
    if (g_border_layer == nil) {
        return;
    }
    if ([g_border_layer animationForKey:@"sf.breathing"] != nil) {
        return;
    }
    CABasicAnimation *pulse = [CABasicAnimation animationWithKeyPath:@"opacity"];
    pulse.fromValue = @(0.72);
    pulse.toValue = @(1.0);
    pulse.duration = 1.2;
    pulse.autoreverses = YES;
    pulse.repeatCount = HUGE_VALF;
    pulse.removedOnCompletion = NO;
    pulse.timingFunction = [CAMediaTimingFunction functionWithName:kCAMediaTimingFunctionEaseInEaseOut];
    [g_border_layer addAnimation:pulse forKey:@"sf.breathing"];
}

static void sf_ensure_window(void) {
    if (g_window != nil) {
        return;
    }
    NSScreen *screen = [NSScreen screens].firstObject ?: [NSScreen mainScreen];
    NSRect frame = screen != nil ? screen.frame : NSMakeRect(0.0, 0.0, 1280.0, 800.0);
    CGFloat scale = screen != nil ? screen.backingScaleFactor : 2.0;

    g_window = [[SfOverlayWindow alloc] initWithContentRect:frame
                                                  styleMask:NSWindowStyleMaskBorderless
                                                    backing:NSBackingStoreBuffered
                                                      defer:NO];
    [g_window setReleasedWhenClosed:NO];
    [g_window setOpaque:NO];
    [g_window setBackgroundColor:[NSColor clearColor]];
    [g_window setIgnoresMouseEvents:YES];
    [g_window setHasShadow:NO];
    [g_window setSharingType:NSWindowSharingNone];
    [g_window setLevel:(NSWindowLevel)(CGWindowLevelForKey(kCGFloatingWindowLevelKey) + 5)];
    [g_window setAnimationBehavior:NSWindowAnimationBehaviorNone];
    [g_window setCollectionBehavior:NSWindowCollectionBehaviorCanJoinAllSpaces |
                                    NSWindowCollectionBehaviorStationary |
                                    NSWindowCollectionBehaviorIgnoresCycle |
                                    NSWindowCollectionBehaviorFullScreenAuxiliary];

    NSView *contentView = [g_window contentView];
    [contentView setWantsLayer:YES];
    CALayer *root = [contentView layer];
    root.backgroundColor = CGColorGetConstantColor(kCGColorClear);
    root.contentsScale = scale;

    g_border_layer = [CAShapeLayer layer];
    g_border_layer.fillColor = NULL;
    g_border_layer.lineWidth = 4.0;
    g_border_layer.shadowRadius = 14.0;
    g_border_layer.shadowOpacity = 0.85f;
    g_border_layer.shadowOffset = CGSizeZero;
    g_border_layer.contentsScale = scale;
    [root addSublayer:g_border_layer];

    g_window_layer = [CAShapeLayer layer];
    g_window_layer.fillColor = NULL;
    g_window_layer.lineWidth = 2.0;
    g_window_layer.shadowRadius = 6.0;
    g_window_layer.shadowOpacity = 0.45f;
    g_window_layer.shadowOffset = CGSizeZero;
    g_window_layer.hidden = YES;
    g_window_layer.contentsScale = scale;
    [root addSublayer:g_window_layer];

    g_target_layer = [CAShapeLayer layer];
    g_target_layer.lineWidth = 2.5;
    g_target_layer.shadowRadius = 8.0;
    g_target_layer.shadowOpacity = 0.65f;
    g_target_layer.shadowOffset = CGSizeZero;
    g_target_layer.hidden = YES;
    g_target_layer.contentsScale = scale;
    [root addSublayer:g_target_layer];

    g_pill_layer = [CALayer layer];
    g_pill_layer.backgroundColor = [NSColor colorWithSRGBRed:15.0 / 255.0
                                                       green:23.0 / 255.0
                                                        blue:42.0 / 255.0
                                                       alpha:0.86].CGColor;
    g_pill_layer.borderWidth = 1.0;
    g_pill_layer.cornerRadius = 15.0;
    g_pill_layer.shadowColor = [NSColor blackColor].CGColor;
    g_pill_layer.shadowOpacity = 0.35f;
    g_pill_layer.shadowRadius = 10.0;
    g_pill_layer.shadowOffset = CGSizeMake(0.0, -2.0);
    g_pill_layer.hidden = YES;
    g_pill_layer.contentsScale = scale;

    g_pill_text = [CATextLayer layer];
    g_pill_text.alignmentMode = kCAAlignmentCenter;
    g_pill_text.truncationMode = kCATruncationEnd;
    g_pill_text.wrapped = NO;
    g_pill_text.contentsScale = scale;
    [g_pill_layer addSublayer:g_pill_text];
    [root addSublayer:g_pill_layer];
}

void sf_overlay_run(void) {
    @autoreleasepool {
        if (atomic_load(&g_should_quit)) {
            return;
        }
        NSApplication *app = [NSApplication sharedApplication];
        [app setActivationPolicy:NSApplicationActivationPolicyAccessory];
        g_delegate = [[SfOverlayAppDelegate alloc] init];
        [app setDelegate:g_delegate];
        sf_ensure_window();
        if (atomic_load(&g_should_quit)) {
            if (g_window != nil) {
                [g_window orderOut:nil];
            }
            return;
        }
        g_app_running = YES;
        [app run];
        g_app_running = NO;
        if (g_window != nil) {
            [g_window orderOut:nil];
        }
    }
}

void sf_overlay_update(
    SfOverlayRect display,
    uint8_t has_window,
    SfOverlayRect window_rect,
    uint8_t has_target,
    SfOverlayRect target_rect,
    uint8_t phase,
    const char *label_utf8,
    uint64_t elapsed_ms
) {
    (void)elapsed_ms;
    if (atomic_load(&g_should_quit)) {
        return;
    }
    NSString *label = label_utf8 != NULL ? [NSString stringWithUTF8String:label_utf8] : @"";
    if (label == nil) {
        label = @"";
    }

    dispatch_async(dispatch_get_main_queue(), ^{
        if (atomic_load(&g_should_quit)) {
            return;
        }
        sf_ensure_window();
        if (g_window == nil) {
            return;
        }

        CGFloat primaryHeight = sf_primary_screen_height();
        SfOverlayRect effectiveDisplay = display;
        if (effectiveDisplay.w <= 0.0 || effectiveDisplay.h <= 0.0) {
            NSScreen *fallback = [NSScreen screens].firstObject ?: [NSScreen mainScreen];
            NSRect f = fallback != nil ? fallback.frame : NSMakeRect(0.0, 0.0, 1280.0, 800.0);
            effectiveDisplay.x = 0.0;
            effectiveDisplay.y = 0.0;
            effectiveDisplay.w = f.size.width;
            effectiveDisplay.h = f.size.height;
        }

        NSRect windowFrame = sf_cg_to_appkit_rect(effectiveDisplay, primaryHeight);
        NSScreen *screen = sf_find_screen_for_appkit_rect(windowFrame);
        CGFloat scale = screen != nil ? screen.backingScaleFactor : 2.0;
        CGFloat menuBarInset = 0.0;
        if (screen != nil) {
            menuBarInset = MAX(0.0, NSMaxY(screen.frame) - NSMaxY(screen.visibleFrame));
        }

        NSColor *phaseNS = sf_phase_color(phase);
        CGColorRef phaseCG = phaseNS.CGColor;

        [CATransaction begin];
        [CATransaction setDisableActions:YES];

        if (!NSEqualRects(g_window.frame, windowFrame)) {
            [g_window setFrame:windowFrame display:NO];
        }

        CGRect bounds = CGRectMake(0.0, 0.0, windowFrame.size.width, windowFrame.size.height);
        CALayer *root = [g_window contentView].layer;
        root.frame = bounds;
        root.contentsScale = scale;

        g_border_layer.frame = bounds;
        g_border_layer.contentsScale = scale;
        g_border_layer.strokeColor = phaseCG;
        g_border_layer.shadowColor = phaseCG;
        CGRect borderRect = CGRectInset(bounds, 3.0, 3.0);
        if (borderRect.size.width > 0.0 && borderRect.size.height > 0.0) {
            CGPathRef borderPath = sf_create_rounded_rect_path(borderRect, 12.0);
            g_border_layer.path = borderPath;
            CGPathRelease(borderPath);
            g_border_layer.hidden = NO;
        } else {
            g_border_layer.hidden = YES;
        }

        g_window_layer.frame = bounds;
        g_window_layer.contentsScale = scale;
        if (has_window != 0 && window_rect.w > 0.0 && window_rect.h > 0.0) {
            CGRect localWin = sf_cg_to_window_local_rect(window_rect, effectiveDisplay);
            CGColorRef winStroke = CGColorCreateCopyWithAlpha(phaseCG, 0.72);
            CGPathRef winPath = sf_create_rounded_rect_path(localWin, 10.0);
            g_window_layer.strokeColor = winStroke;
            g_window_layer.shadowColor = winStroke;
            g_window_layer.path = winPath;
            g_window_layer.hidden = NO;
            CGPathRelease(winPath);
            if (winStroke != NULL) {
                CGColorRelease(winStroke);
            }
        } else {
            g_window_layer.hidden = YES;
        }

        g_target_layer.frame = bounds;
        g_target_layer.contentsScale = scale;
        if (has_target != 0 && target_rect.w > 0.0 && target_rect.h > 0.0) {
            CGRect localTarget = sf_cg_to_window_local_rect(target_rect, effectiveDisplay);
            CGColorRef targetFill = CGColorCreateCopyWithAlpha(phaseCG, 0.14);
            CGPathRef targetPath = sf_create_rounded_rect_path(localTarget, 8.0);
            g_target_layer.strokeColor = phaseCG;
            g_target_layer.fillColor = targetFill;
            g_target_layer.shadowColor = phaseCG;
            g_target_layer.path = targetPath;
            g_target_layer.hidden = NO;
            CGPathRelease(targetPath);
            if (targetFill != NULL) {
                CGColorRelease(targetFill);
            }
        } else {
            g_target_layer.hidden = YES;
        }

        g_pill_layer.contentsScale = scale;
        g_pill_text.contentsScale = scale;
        if (label.length > 0 && bounds.size.width > 40.0) {
            NSFont *font = [NSFont systemFontOfSize:12.5 weight:NSFontWeightBold];
            NSMutableParagraphStyle *para = [[NSMutableParagraphStyle alloc] init];
            para.alignment = NSTextAlignmentCenter;
            para.lineBreakMode = NSLineBreakByTruncatingTail;
            NSDictionary *attrs = @{
                NSFontAttributeName: font,
                NSForegroundColorAttributeName: [NSColor whiteColor],
                NSParagraphStyleAttributeName: para,
            };
            NSAttributedString *attrText = [[NSAttributedString alloc] initWithString:label attributes:attrs];
            NSSize measured = [attrText size];
            CGFloat pillH = 30.0;
            CGFloat maxAllowedW = MAX(120.0, MIN(520.0, bounds.size.width - 24.0));
            CGFloat minAllowedW = MIN(220.0, maxAllowedW);
            CGFloat pillW = MAX(minAllowedW, MIN(maxAllowedW, ceil(measured.width) + 32.0));
            CGFloat pillX = floor((bounds.size.width - pillW) * 0.5);
            CGFloat pillY = MAX(12.0, bounds.size.height - menuBarInset - 14.0 - pillH);

            g_pill_layer.frame = CGRectMake(pillX, pillY, pillW, pillH);
            g_pill_layer.borderColor = phaseCG;
            CGPathRef pillShadowPath = sf_create_rounded_rect_path(CGRectMake(0.0, 0.0, pillW, pillH), 15.0);
            g_pill_layer.shadowPath = pillShadowPath;
            CGPathRelease(pillShadowPath);

            CGFloat textH = ceil(measured.height);
            CGFloat textY = floor((pillH - textH) * 0.5);
            g_pill_text.frame = CGRectMake(14.0, textY, MAX(0.0, pillW - 28.0), textH);
            g_pill_text.string = attrText;
            g_pill_layer.hidden = NO;
        } else {
            g_pill_layer.hidden = YES;
        }

        [CATransaction commit];

        sf_ensure_breathing_animation();
        [g_window orderFrontRegardless];
    });
}

void sf_overlay_hide(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        if (g_window != nil) {
            [g_window orderOut:nil];
        }
    });
}

void sf_overlay_quit(void) {
    atomic_store(&g_should_quit, true);
    dispatch_async(dispatch_get_main_queue(), ^{
        sf_stop_app_on_main();
    });
}
