@import Cocoa;
@import QuartzCore;
@import CoreGraphics;

#include <math.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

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
static CALayer *g_ripple_container = nil;
static CALayer *g_cursor_container = nil;
static CALayer *g_bot_root = nil;
static CAShapeLayer *g_cursor_beak = nil;
static CAShapeLayer *g_cursor_body = nil;
static CAShapeLayer *g_cursor_sheen = nil;
static CALayer *g_eye_group = nil;
static CAShapeLayer *g_eye_left = nil;
static CAShapeLayer *g_eye_right = nil;
static CAShapeLayer *g_glint_left = nil;
static CAShapeLayer *g_glint_right = nil;
static CALayer *g_smile_group = nil;
static CAShapeLayer *g_smile_left = nil;
static CAShapeLayer *g_smile_right = nil;
static CAShapeLayer *g_blush_left = nil;
static CAShapeLayer *g_blush_right = nil;
static CALayer *g_cursor_tag = nil;
static CATextLayer *g_cursor_tag_text = nil;
static CGSize g_cursor_tag_size = {0.0, 0.0};
static BOOL g_cursor_visible = NO;
static CGPoint g_cursor_pos = {0.0, 0.0};
static uint8_t g_current_phase = 0;
static BOOL g_has_gaze = NO;
static CGPoint g_gaze_local = {0.0, 0.0};
static CGFloat g_eye_offset_x = 0.0;
static CGFloat g_eye_offset_y = 0.0;
static NSTimer *g_gaze_timer = nil;
static CFTimeInterval g_start_time = 0.0;

static const CGFloat kBotCenterX = 21.5;
static const CGFloat kBotCenterY = -21.5;
static const CGFloat kBotSize = 36.0;
static const CGFloat kEyeSpacing = 6.8;
static const CGFloat kEyeWidth = 2.9;
static const CGFloat kEyeHeight = 7.8;

static void sf_stop_gaze_timer(void) {
    if (g_gaze_timer != nil) {
        [g_gaze_timer invalidate];
        g_gaze_timer = nil;
    }
}

static void sf_reset_cursor_and_ripples(void) {
    sf_stop_gaze_timer();
    g_cursor_visible = NO;
    g_has_gaze = NO;
    g_eye_offset_x = 0.0;
    g_eye_offset_y = 0.0;
    if (g_cursor_container != nil) {
        [g_cursor_container removeAnimationForKey:@"sf.cursor.glide"];
        g_cursor_container.hidden = YES;
    }
    if (g_bot_root != nil) {
        [g_bot_root removeAnimationForKey:@"sf.bot.pop"];
    }
    if (g_ripple_container != nil) {
        NSArray<CALayer *> *sublayers = [g_ripple_container.sublayers copy];
        for (CALayer *layer in sublayers) {
            [layer removeAllAnimations];
            [layer removeFromSuperlayer];
        }
    }
}

static void sf_stop_app_on_main(void) {
    sf_reset_cursor_and_ripples();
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

static NSColor *sf_gold_color(void) {
    return [NSColor colorWithSRGBRed:0xE9 / 255.0 green:0xC4 / 255.0 blue:0x6A / 255.0 alpha:1.0];
}

static NSColor *sf_navy_color(CGFloat alpha) {
    return [NSColor colorWithSRGBRed:0x12 / 255.0 green:0x21 / 255.0 blue:0x3A / 255.0 alpha:alpha];
}

static NSColor *sf_dark_eye_color(void) {
    return [NSColor colorWithSRGBRed:0x15 / 255.0 green:0x15 / 255.0 blue:0x15 / 255.0 alpha:1.0];
}

static NSColor *sf_blush_color(void) {
    return [NSColor colorWithSRGBRed:0xFF / 255.0 green:0xB9 / 255.0 blue:0xA6 / 255.0 alpha:0.86];
}

static NSColor *sf_phase_color(uint8_t phase) {
    switch (phase) {
        case 0:
            return sf_gold_color();
        case 1:
            return sf_gold_color();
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

static NSColor *sf_bot_body_color(uint8_t phase) {
    switch (phase) {
        case 4:
            return [NSColor colorWithSRGBRed:0xFF / 255.0 green:0x94 / 255.0 blue:0x66 / 255.0 alpha:1.0];
        case 6:
            return [NSColor colorWithSRGBRed:0xF8 / 255.0 green:0x71 / 255.0 blue:0x71 / 255.0 alpha:1.0];
        default:
            return sf_gold_color();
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

static CGPoint sf_byeol_pt(CGFloat sx, CGFloat sy, CGFloat cx, CGFloat cy, CGFloat size) {
    CGFloat s = size / 100.0;
    return CGPointMake(cx + (sx - 50.0) * s, cy + (50.0 - sy) * s);
}

static CGPathRef sf_create_byeol_path(CGFloat cx, CGFloat cy, CGFloat size) {
    CGMutablePathRef p = CGPathCreateMutable();
    CGPoint p0 = sf_byeol_pt(46.0, 11.0, cx, cy, size);
    CGPoint topCtrl = sf_byeol_pt(50.0, 6.2, cx, cy, size);
    CGPoint p1 = sf_byeol_pt(54.0, 11.0, cx, cy, size);
    CGPoint w1 = sf_byeol_pt(63.0, 37.0, cx, cy, size);
    CGPoint p2 = sf_byeol_pt(89.0, 46.0, cx, cy, size);
    CGPoint rightCtrl = sf_byeol_pt(93.8, 50.0, cx, cy, size);
    CGPoint p3 = sf_byeol_pt(89.0, 54.0, cx, cy, size);
    CGPoint w2 = sf_byeol_pt(63.0, 63.0, cx, cy, size);
    CGPoint p4 = sf_byeol_pt(54.0, 89.0, cx, cy, size);
    CGPoint botCtrl = sf_byeol_pt(50.0, 93.8, cx, cy, size);
    CGPoint p5 = sf_byeol_pt(46.0, 89.0, cx, cy, size);
    CGPoint w3 = sf_byeol_pt(37.0, 63.0, cx, cy, size);
    CGPoint p6 = sf_byeol_pt(11.0, 54.0, cx, cy, size);
    CGPoint leftCtrl = sf_byeol_pt(6.2, 50.0, cx, cy, size);
    CGPoint p7 = sf_byeol_pt(11.0, 46.0, cx, cy, size);
    CGPoint w4 = sf_byeol_pt(37.0, 37.0, cx, cy, size);

    CGPathMoveToPoint(p, NULL, p0.x, p0.y);
    CGPathAddQuadCurveToPoint(p, NULL, topCtrl.x, topCtrl.y, p1.x, p1.y);
    CGPathAddQuadCurveToPoint(p, NULL, w1.x, w1.y, p2.x, p2.y);
    CGPathAddQuadCurveToPoint(p, NULL, rightCtrl.x, rightCtrl.y, p3.x, p3.y);
    CGPathAddQuadCurveToPoint(p, NULL, w2.x, w2.y, p4.x, p4.y);
    CGPathAddQuadCurveToPoint(p, NULL, botCtrl.x, botCtrl.y, p5.x, p5.y);
    CGPathAddQuadCurveToPoint(p, NULL, w3.x, w3.y, p6.x, p6.y);
    CGPathAddQuadCurveToPoint(p, NULL, leftCtrl.x, leftCtrl.y, p7.x, p7.y);
    CGPathAddQuadCurveToPoint(p, NULL, w4.x, w4.y, p0.x, p0.y);
    CGPathCloseSubpath(p);
    return p;
}

static CGPathRef sf_create_pointer_beak_path(void) {
    CGMutablePathRef p = CGPathCreateMutable();
    CGPathMoveToPoint(p, NULL, 0.0, 0.0);
    CGPathAddLineToPoint(p, NULL, 3.2, -13.2);
    CGPathAddQuadCurveToPoint(p, NULL, 9.2, -11.4, 15.6, -15.6);
    CGPathAddQuadCurveToPoint(p, NULL, 11.4, -9.2, 13.2, -3.2);
    CGPathCloseSubpath(p);
    return p;
}

static CGPathRef sf_create_smile_arc_path(CGFloat halfW, CGFloat archH) {
    CGMutablePathRef p = CGPathCreateMutable();
    CGPathMoveToPoint(p, NULL, -halfW, -archH * 0.45);
    CGPathAddQuadCurveToPoint(p, NULL, 0.0, archH, halfW, -archH * 0.45);
    return p;
}

static double sf_noise01(uint32_t seed, int32_t n) {
    uint32_t h = seed ^ ((uint32_t)n * 0x9E3779B1u);
    h = (h ^ (h >> 16)) * 0x85EBCA6Bu;
    h = (h ^ (h >> 13)) * 0xC2B2AE35u;
    return (double)(h ^ (h >> 16)) / 4294967296.0;
}

static CGFloat sf_blink_closed(double t) {
    int32_t slot = (int32_t)floor(t / 4.2);
    double closed = 0.0;
    for (int32_t s = slot - 1; s <= slot; s++) {
        double start = (double)s * 4.2 + 0.5 + sf_noise01(0x57A4F411u, s * 2) * 2.9;
        int blinks = sf_noise01(0x57A4F411u, s * 2 + 1) > 0.8 ? 2 : 1;
        for (int i = 0; i < blinks; i++) {
            double phase = (t - start - (double)i * 0.34) / 0.19;
            if (phase > 0.0 && phase < 1.0) {
                double v = sin(M_PI * phase);
                if (v > closed) {
                    closed = v;
                }
            }
        }
    }
    return (CGFloat)closed;
}

static void sf_update_bot_eyes_tick(void) {
    if (!g_cursor_visible || g_window == nil || g_cursor_container == nil || g_eye_group == nil) {
        return;
    }

    CGPoint cursorNow = g_cursor_pos;
    if ([g_cursor_container animationForKey:@"sf.cursor.glide"] != nil) {
        CALayer *pres = g_cursor_container.presentationLayer;
        if (pres != nil) {
            cursorNow = pres.position;
        }
    }
    CGPoint faceLocal = CGPointMake(cursorNow.x + kBotCenterX, cursorNow.y + kBotCenterY);

    CGPoint targetLocal;
    if (g_has_gaze) {
        targetLocal = g_gaze_local;
    } else {
        NSPoint mouseScreen = [NSEvent mouseLocation];
        NSRect winFrame = g_window.frame;
        targetLocal = CGPointMake(mouseScreen.x - winFrame.origin.x, mouseScreen.y - winFrame.origin.y);
    }

    CGFloat dx = targetLocal.x - faceLocal.x;
    CGFloat dy = targetLocal.y - faceLocal.y;
    CGFloat dist = (CGFloat)hypot((double)dx, (double)dy);
    CGFloat goalX = 0.0;
    CGFloat goalY = 0.0;
    if (dist > 1.0) {
        CGFloat weight = dist / (dist + 44.0);
        goalX = (dx / dist) * 2.6 * weight;
        goalY = (dy / dist) * 2.1 * weight;
    }

    g_eye_offset_x += (goalX - g_eye_offset_x) * 0.30;
    g_eye_offset_y += (goalY - g_eye_offset_y) * 0.30;

    double elapsed = (double)(CACurrentMediaTime() - g_start_time);
    CGFloat blink = sf_blink_closed(elapsed);
    CGFloat baseScaleY = (g_current_phase == 4) ? 1.12 : 1.0;
    CGFloat eyeScaleY = MAX(0.10, baseScaleY * (1.0 - 0.90 * blink));

    [CATransaction begin];
    [CATransaction setDisableActions:YES];
    g_eye_group.position = CGPointMake(kBotCenterX + 0.8 + g_eye_offset_x, kBotCenterY + g_eye_offset_y);
    if (g_current_phase == 5) {
        g_eye_group.hidden = YES;
        g_smile_group.hidden = NO;
        g_smile_group.position = CGPointMake(kBotCenterX + 0.6 + g_eye_offset_x * 0.35, kBotCenterY + g_eye_offset_y * 0.35);
    } else {
        g_eye_group.hidden = NO;
        g_smile_group.hidden = YES;
        CATransform3D leftT = CATransform3DMakeScale(1.0, eyeScaleY, 1.0);
        CATransform3D rightT = CATransform3DMakeScale(1.0, eyeScaleY, 1.0);
        if (g_current_phase == 6) {
            leftT = CATransform3DRotate(leftT, 0.22, 0.0, 0.0, 1.0);
            rightT = CATransform3DRotate(rightT, -0.22, 0.0, 0.0, 1.0);
        }
        g_eye_left.transform = leftT;
        g_eye_right.transform = rightT;
        g_glint_left.hidden = (blink > 0.55);
        g_glint_right.hidden = (blink > 0.55);
    }
    [CATransaction commit];
}

static void sf_ensure_gaze_timer(void) {
    if (g_gaze_timer != nil) {
        return;
    }
    g_gaze_timer = [NSTimer scheduledTimerWithTimeInterval:(1.0 / 30.0)
                                                   repeats:YES
                                                     block:^(NSTimer *timer) {
                                                         (void)timer;
                                                         if (atomic_load(&g_should_quit) || !g_cursor_visible) {
                                                             sf_stop_gaze_timer();
                                                             return;
                                                         }
                                                         sf_update_bot_eyes_tick();
                                                     }];
    [[NSRunLoop mainRunLoop] addTimer:g_gaze_timer forMode:NSRunLoopCommonModes];
}

static void sf_trigger_bot_click_pop(void) {
    if (g_bot_root == nil) {
        return;
    }
    CAKeyframeAnimation *pop = [CAKeyframeAnimation animationWithKeyPath:@"transform.scale"];
    pop.values = @[@(1.0), @(0.88), @(1.14), @(1.0)];
    pop.keyTimes = @[@(0.0), @(0.22), @(0.62), @(1.0)];
    pop.duration = 0.26;
    pop.timingFunction = [CAMediaTimingFunction functionWithControlPoints:0.34f :1.45f :0.64f :1.0f];
    pop.removedOnCompletion = YES;
    [g_bot_root addAnimation:pop forKey:@"sf.bot.pop"];
}

static CAShapeLayer *sf_make_ripple_ring(CGFloat radius, CGFloat lineWidth, CGColorRef strokeColor, CGPoint center, CGFloat scale) {
    CGRect circleRect = CGRectMake(-radius, -radius, radius * 2.0, radius * 2.0);
    CAShapeLayer *ring = [CAShapeLayer layer];
    ring.bounds = circleRect;
    ring.position = center;
    ring.fillColor = NULL;
    ring.strokeColor = strokeColor;
    ring.lineWidth = lineWidth;
    ring.opacity = 0.0f;
    ring.transform = CATransform3DMakeScale(2.3, 2.3, 1.0);
    ring.contentsScale = scale;
    CGPathRef circlePath = CGPathCreateWithEllipseInRect(circleRect, NULL);
    ring.path = circlePath;
    CGPathRelease(circlePath);
    return ring;
}

static CAAnimationGroup *sf_make_ripple_group(void) {
    CAMediaTimingFunction *easeOut = [CAMediaTimingFunction functionWithControlPoints:0.16f :1.0f :0.30f :1.0f];

    CABasicAnimation *scaleAnim = [CABasicAnimation animationWithKeyPath:@"transform.scale"];
    scaleAnim.fromValue = @(0.25);
    scaleAnim.toValue = @(2.3);
    scaleAnim.duration = 0.36;
    scaleAnim.timingFunction = easeOut;

    CABasicAnimation *opacityAnim = [CABasicAnimation animationWithKeyPath:@"opacity"];
    opacityAnim.fromValue = @(0.9);
    opacityAnim.toValue = @(0.0);
    opacityAnim.duration = 0.36;
    opacityAnim.timingFunction = easeOut;

    CAAnimationGroup *group = [CAAnimationGroup animation];
    group.animations = @[scaleAnim, opacityAnim];
    group.duration = 0.36;
    group.removedOnCompletion = YES;
    return group;
}

static void sf_trigger_click_ripple(CGPoint center, CGColorRef phaseCG, CGFloat scale) {
    if (g_ripple_container == nil) {
        return;
    }
    NSArray<CALayer *> *existing = [g_ripple_container.sublayers copy];
    if (existing.count >= 16) {
        NSUInteger excess = existing.count - 14;
        for (NSUInteger i = 0; i < excess; i++) {
            CALayer *oldest = existing[i];
            [oldest removeAllAnimations];
            [oldest removeFromSuperlayer];
        }
    }

    CGColorRef goldCG = sf_gold_color().CGColor;
    CAShapeLayer *outerRing = sf_make_ripple_ring(16.0, 2.4, phaseCG, center, scale);
    CAShapeLayer *innerRing = sf_make_ripple_ring(10.5, 1.6, goldCG, center, scale);

    [CATransaction begin];
    [CATransaction setDisableActions:YES];
    [g_ripple_container addSublayer:outerRing];
    [g_ripple_container addSublayer:innerRing];
    [CATransaction commit];

    [CATransaction begin];
    [CATransaction setCompletionBlock:^{
        [outerRing removeFromSuperlayer];
        [innerRing removeFromSuperlayer];
    }];
    [outerRing addAnimation:sf_make_ripple_group() forKey:@"sf.ripple.outer"];
    [innerRing addAnimation:sf_make_ripple_group() forKey:@"sf.ripple.inner"];
    [CATransaction commit];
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

static CAShapeLayer *sf_make_pill_eye(CGPoint pos, CGFloat scale, CAShapeLayer *__strong *outGlint) {
    CGRect r = CGRectMake(-kEyeWidth * 0.5, -kEyeHeight * 0.5, kEyeWidth, kEyeHeight);
    CAShapeLayer *eye = [CAShapeLayer layer];
    eye.bounds = r;
    eye.position = pos;
    CGPathRef eyePath = sf_create_rounded_rect_path(r, kEyeWidth * 0.5);
    eye.path = eyePath;
    CGPathRelease(eyePath);
    eye.fillColor = sf_dark_eye_color().CGColor;
    eye.contentsScale = scale;

    CAShapeLayer *glint = [CAShapeLayer layer];
    CGRect gr = CGRectMake(-0.55, -0.55, 1.1, 1.1);
    CGPathRef gp = CGPathCreateWithEllipseInRect(gr, NULL);
    glint.path = gp;
    CGPathRelease(gp);
    glint.bounds = gr;
    glint.position = CGPointMake(-0.45, kEyeHeight * 0.22);
    glint.fillColor = [NSColor colorWithSRGBRed:1.0 green:0.992 blue:0.96 alpha:0.92].CGColor;
    glint.contentsScale = scale;
    [eye addSublayer:glint];
    if (outGlint != NULL) {
        *outGlint = glint;
    }
    return eye;
}

static void sf_ensure_window(void) {
    if (g_window != nil) {
        return;
    }
    g_start_time = CACurrentMediaTime();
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
    const char *capture_env = getenv("STARFALL_OVERLAY_CAPTURE");
    BOOL allow_capture = capture_env != NULL && strcmp(capture_env, "1") == 0;
    [g_window setSharingType:allow_capture ? NSWindowSharingReadOnly : NSWindowSharingNone];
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

    g_ripple_container = [CALayer layer];
    g_ripple_container.masksToBounds = NO;
    g_ripple_container.contentsScale = scale;
    [root addSublayer:g_ripple_container];

    g_cursor_container = [CALayer layer];
    g_cursor_container.bounds = CGRectZero;
    g_cursor_container.masksToBounds = NO;
    g_cursor_container.hidden = YES;
    g_cursor_container.contentsScale = scale;

    g_bot_root = [CALayer layer];
    g_bot_root.bounds = CGRectZero;
    g_bot_root.position = CGPointZero;
    g_bot_root.masksToBounds = NO;
    g_bot_root.contentsScale = scale;

    g_cursor_beak = [CAShapeLayer layer];
    CGPathRef beakPath = sf_create_pointer_beak_path();
    g_cursor_beak.path = beakPath;
    g_cursor_beak.fillColor = sf_gold_color().CGColor;
    g_cursor_beak.strokeColor = sf_navy_color(1.0).CGColor;
    g_cursor_beak.lineWidth = 1.6;
    g_cursor_beak.lineJoin = kCALineJoinRound;
    g_cursor_beak.lineCap = kCALineCapRound;
    g_cursor_beak.shadowColor = [NSColor blackColor].CGColor;
    g_cursor_beak.shadowOpacity = 0.38f;
    g_cursor_beak.shadowRadius = 4.0;
    g_cursor_beak.shadowOffset = CGSizeMake(0.0, -2.0);
    g_cursor_beak.contentsScale = scale;
    CGPathRelease(beakPath);
    [g_bot_root addSublayer:g_cursor_beak];

    g_cursor_body = [CAShapeLayer layer];
    CGPathRef bodyPath = sf_create_byeol_path(kBotCenterX, kBotCenterY, kBotSize);
    g_cursor_body.path = bodyPath;
    g_cursor_body.fillColor = sf_gold_color().CGColor;
    g_cursor_body.strokeColor = sf_navy_color(1.0).CGColor;
    g_cursor_body.lineWidth = 1.6;
    g_cursor_body.lineJoin = kCALineJoinRound;
    g_cursor_body.lineCap = kCALineCapRound;
    g_cursor_body.shadowColor = [NSColor blackColor].CGColor;
    g_cursor_body.shadowOpacity = 0.42f;
    g_cursor_body.shadowRadius = 6.0;
    g_cursor_body.shadowOffset = CGSizeMake(0.0, -2.5);
    g_cursor_body.shadowPath = bodyPath;
    g_cursor_body.contentsScale = scale;
    CGPathRelease(bodyPath);
    [g_bot_root addSublayer:g_cursor_body];

    g_cursor_sheen = [CAShapeLayer layer];
    CGPathRef sheenPath = sf_create_byeol_path(kBotCenterX - 1.4, kBotCenterY + 1.8, kBotSize * 0.62);
    g_cursor_sheen.path = sheenPath;
    g_cursor_sheen.fillColor = [NSColor colorWithSRGBRed:1.0 green:0.969 blue:0.878 alpha:0.28].CGColor;
    g_cursor_sheen.strokeColor = NULL;
    g_cursor_sheen.contentsScale = scale;
    CGPathRelease(sheenPath);
    [g_bot_root addSublayer:g_cursor_sheen];

    g_eye_group = [CALayer layer];
    g_eye_group.bounds = CGRectZero;
    g_eye_group.position = CGPointMake(kBotCenterX + 0.8, kBotCenterY);
    g_eye_group.masksToBounds = NO;
    g_eye_group.contentsScale = scale;
    g_eye_left = sf_make_pill_eye(CGPointMake(-kEyeSpacing * 0.5, 0.0), scale, &g_glint_left);
    g_eye_right = sf_make_pill_eye(CGPointMake(kEyeSpacing * 0.5, 0.0), scale, &g_glint_right);
    [g_eye_group addSublayer:g_eye_left];
    [g_eye_group addSublayer:g_eye_right];
    [g_bot_root addSublayer:g_eye_group];

    g_smile_group = [CALayer layer];
    g_smile_group.bounds = CGRectZero;
    g_smile_group.position = CGPointMake(kBotCenterX + 0.6, kBotCenterY);
    g_smile_group.masksToBounds = NO;
    g_smile_group.hidden = YES;
    g_smile_group.contentsScale = scale;

    CGPathRef smilePath = sf_create_smile_arc_path(2.4, 2.3);
    g_smile_left = [CAShapeLayer layer];
    g_smile_left.path = smilePath;
    g_smile_left.position = CGPointMake(-kEyeSpacing * 0.5, 0.6);
    g_smile_left.fillColor = NULL;
    g_smile_left.strokeColor = sf_dark_eye_color().CGColor;
    g_smile_left.lineWidth = 1.7;
    g_smile_left.lineCap = kCALineCapRound;
    g_smile_left.contentsScale = scale;

    g_smile_right = [CAShapeLayer layer];
    g_smile_right.path = smilePath;
    g_smile_right.position = CGPointMake(kEyeSpacing * 0.5, 0.6);
    g_smile_right.fillColor = NULL;
    g_smile_right.strokeColor = sf_dark_eye_color().CGColor;
    g_smile_right.lineWidth = 1.7;
    g_smile_right.lineCap = kCALineCapRound;
    g_smile_right.contentsScale = scale;
    CGPathRelease(smilePath);

    CGRect blushRect = CGRectMake(-2.4, -1.4, 4.8, 2.8);
    CGPathRef blushPath = CGPathCreateWithEllipseInRect(blushRect, NULL);
    g_blush_left = [CAShapeLayer layer];
    g_blush_left.bounds = blushRect;
    g_blush_left.position = CGPointMake(-kEyeSpacing * 0.72, -3.4);
    g_blush_left.path = blushPath;
    g_blush_left.fillColor = sf_blush_color().CGColor;
    g_blush_left.contentsScale = scale;

    g_blush_right = [CAShapeLayer layer];
    g_blush_right.bounds = blushRect;
    g_blush_right.position = CGPointMake(kEyeSpacing * 0.72, -3.4);
    g_blush_right.path = blushPath;
    g_blush_right.fillColor = sf_blush_color().CGColor;
    g_blush_right.contentsScale = scale;
    CGPathRelease(blushPath);

    [g_smile_group addSublayer:g_blush_left];
    [g_smile_group addSublayer:g_blush_right];
    [g_smile_group addSublayer:g_smile_left];
    [g_smile_group addSublayer:g_smile_right];
    [g_bot_root addSublayer:g_smile_group];

    [g_cursor_container addSublayer:g_bot_root];

    NSColor *goldNS = sf_gold_color();
    NSFont *tagFont = [NSFont systemFontOfSize:10.0 weight:NSFontWeightBold];
    NSDictionary *tagAttrs = @{
        NSFontAttributeName: tagFont,
        NSForegroundColorAttributeName: goldNS,
    };
    NSAttributedString *tagAttrText = [[NSAttributedString alloc] initWithString:@"✦ Starfall"
                                                                      attributes:tagAttrs];
    NSSize tagMeasured = [tagAttrText size];
    CGFloat tagW = ceil(tagMeasured.width) + 14.0;
    CGFloat tagH = 18.0;
    g_cursor_tag_size = CGSizeMake(tagW, tagH);

    g_cursor_tag = [CALayer layer];
    g_cursor_tag.frame = CGRectMake(20.0, -54.0, tagW, tagH);
    g_cursor_tag.backgroundColor = sf_navy_color(0.92).CGColor;
    g_cursor_tag.borderColor = goldNS.CGColor;
    g_cursor_tag.borderWidth = 1.0;
    g_cursor_tag.cornerRadius = 8.0;
    g_cursor_tag.shadowColor = [NSColor blackColor].CGColor;
    g_cursor_tag.shadowOpacity = 0.35f;
    g_cursor_tag.shadowRadius = 4.0;
    g_cursor_tag.shadowOffset = CGSizeMake(0.0, -1.5);
    CGPathRef tagShadowPath = sf_create_rounded_rect_path(CGRectMake(0.0, 0.0, tagW, tagH), 8.0);
    g_cursor_tag.shadowPath = tagShadowPath;
    CGPathRelease(tagShadowPath);
    g_cursor_tag.contentsScale = scale;

    g_cursor_tag_text = [CATextLayer layer];
    CGFloat tagTextH = ceil(tagMeasured.height);
    CGFloat tagTextY = floor((tagH - tagTextH) * 0.5);
    g_cursor_tag_text.frame = CGRectMake(7.0, tagTextY, MAX(0.0, tagW - 14.0), tagTextH);
    g_cursor_tag_text.alignmentMode = kCAAlignmentCenter;
    g_cursor_tag_text.wrapped = NO;
    g_cursor_tag_text.string = tagAttrText;
    g_cursor_tag_text.contentsScale = scale;
    [g_cursor_tag addSublayer:g_cursor_tag_text];
    [g_cursor_container addSublayer:g_cursor_tag];
    [root addSublayer:g_cursor_container];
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
        sf_stop_gaze_timer();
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
    uint64_t elapsed_ms,
    uint8_t has_cursor,
    double cursor_x,
    double cursor_y,
    uint8_t click_ripple,
    uint8_t has_gaze,
    double gaze_x,
    double gaze_y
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
        CGColorRef botBodyCG = sf_bot_body_color(phase).CGColor;
        g_current_phase = phase;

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

        g_ripple_container.frame = bounds;
        g_ripple_container.contentsScale = scale;
        g_cursor_container.contentsScale = scale;
        g_bot_root.contentsScale = scale;
        g_cursor_beak.contentsScale = scale;
        g_cursor_body.contentsScale = scale;
        g_cursor_sheen.contentsScale = scale;
        g_eye_group.contentsScale = scale;
        g_eye_left.contentsScale = scale;
        g_eye_right.contentsScale = scale;
        g_glint_left.contentsScale = scale;
        g_glint_right.contentsScale = scale;
        g_smile_group.contentsScale = scale;
        g_smile_left.contentsScale = scale;
        g_smile_right.contentsScale = scale;
        g_blush_left.contentsScale = scale;
        g_blush_right.contentsScale = scale;
        g_cursor_tag.contentsScale = scale;
        g_cursor_tag_text.contentsScale = scale;

        if (has_gaze != 0) {
            g_has_gaze = YES;
            g_gaze_local = CGPointMake(
                gaze_x - effectiveDisplay.x,
                effectiveDisplay.h - (gaze_y - effectiveDisplay.y)
            );
        } else {
            g_has_gaze = NO;
        }

        BOOL shouldRipple = NO;
        CGPoint cursorLocal = CGPointZero;
        if (has_cursor != 0) {
            CGFloat localX = cursor_x - effectiveDisplay.x;
            CGFloat localY = effectiveDisplay.h - (cursor_y - effectiveDisplay.y);
            cursorLocal = CGPointMake(localX, localY);

            g_cursor_beak.fillColor = botBodyCG;
            g_cursor_body.fillColor = botBodyCG;

            CGFloat tagW = g_cursor_tag_size.width;
            CGFloat tagH = g_cursor_tag_size.height;
            CGFloat tagX = (localX + 20.0 + tagW > bounds.size.width - 6.0) ? -(tagW + 6.0) : 20.0;
            CGFloat tagY = (localY - 54.0 < 6.0) ? 6.0 : -54.0;
            g_cursor_tag.frame = CGRectMake(tagX, tagY, tagW, tagH);

            if (g_cursor_visible) {
                CGPoint fromPos = g_cursor_pos;
                if ([g_cursor_container animationForKey:@"sf.cursor.glide"] != nil) {
                    CALayer *presentation = g_cursor_container.presentationLayer;
                    if (presentation != nil) {
                        fromPos = presentation.position;
                    }
                }
                g_cursor_container.position = cursorLocal;
                g_cursor_container.hidden = NO;
                CGFloat dx = cursorLocal.x - fromPos.x;
                CGFloat dy = cursorLocal.y - fromPos.y;
                if (dx * dx + dy * dy > 0.25) {
                    CABasicAnimation *glide = [CABasicAnimation animationWithKeyPath:@"position"];
                    glide.fromValue = [NSValue valueWithPoint:NSPointFromCGPoint(fromPos)];
                    glide.toValue = [NSValue valueWithPoint:NSPointFromCGPoint(cursorLocal)];
                    glide.duration = 0.18;
                    glide.timingFunction = [CAMediaTimingFunction functionWithControlPoints:0.22f :1.0f :0.36f :1.0f];
                    glide.removedOnCompletion = YES;
                    [g_cursor_container addAnimation:glide forKey:@"sf.cursor.glide"];
                }
            } else {
                [g_cursor_container removeAnimationForKey:@"sf.cursor.glide"];
                g_cursor_container.position = cursorLocal;
                g_cursor_container.hidden = NO;
                g_cursor_visible = YES;
            }
            g_cursor_pos = cursorLocal;
            shouldRipple = (click_ripple != 0);
        } else {
            sf_stop_gaze_timer();
            [g_cursor_container removeAnimationForKey:@"sf.cursor.glide"];
            g_cursor_container.hidden = YES;
            g_cursor_visible = NO;
        }

        [CATransaction commit];

        if (g_cursor_visible) {
            sf_update_bot_eyes_tick();
            sf_ensure_gaze_timer();
        }
        if (shouldRipple) {
            sf_trigger_bot_click_pop();
            sf_trigger_click_ripple(cursorLocal, phaseCG, scale);
        }

        sf_ensure_breathing_animation();
        [g_window orderFrontRegardless];
    });
}

void sf_overlay_hide(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        sf_reset_cursor_and_ripples();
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
