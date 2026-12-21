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

typedef struct {
    CGFloat cY;
    CGFloat sY;
    CGFloat cP;
    CGFloat sP;
} SfViewBasis;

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

#define SF_SLICE_COUNT 9

static _Atomic bool g_should_quit = false;
static BOOL g_app_running = NO;
static SfOverlayWindow *g_window = nil;
static SfOverlayAppDelegate *g_delegate = nil;
static CAShapeLayer *g_border_layer = nil;
static CALayer *g_ripple_container = nil;
static CALayer *g_cursor_container = nil;
static CALayer *g_bot_root = nil;
static CAShapeLayer *g_body_slices[SF_SLICE_COUNT] = {nil};
static CAShapeLayer *g_eye_left = nil;
static CAShapeLayer *g_eye_right = nil;
static BOOL g_cursor_visible = NO;
static CGPoint g_cursor_pos = {0.0, 0.0};
static uint8_t g_current_phase = 0;
static BOOL g_has_gaze = NO;
static CGPoint g_gaze_local = {0.0, 0.0};
static CGFloat g_smooth_gx = 0.0;
static CGFloat g_smooth_gy = 0.0;
static CGFloat g_smooth_weight = 0.0;
static NSTimer *g_gaze_timer = nil;
static CFTimeInterval g_start_time = 0.0;

static const CGFloat kBotOffsetX = 24.0;
static const CGFloat kBotOffsetY = -24.0;
static const CGFloat kBotSize = 44.0;
static const CGFloat kHalfDepth = 9.5;
static const CGFloat kEyeLift = 0.6;
static const CGFloat kEyeCenterX = 56.0;
static const CGFloat kEyeCenterY = 50.0;
static const CGFloat kEyeSpacing = 15.0;
static const CGFloat kEyeW = 6.38;
static const CGFloat kEyeH = 17.54;
static const CGFloat kGazeMaxX = 2.4;
static const CGFloat kGazeMaxY = 1.75;
static const CGFloat kBaseYaw = -0.30;
static const CGFloat kBasePitch = 0.20;
static const CGFloat kLookYaw = 0.32;
static const CGFloat kLookPitch = 0.18;
static const CGFloat kLookEyes = 0.70;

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
    g_smooth_gx = 0.0;
    g_smooth_gy = 0.0;
    g_smooth_weight = 0.0;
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

static NSColor *sf_dark_ink_color(void) {
    return [NSColor colorWithSRGBRed:20.0 / 255.0 green:22.0 / 255.0 blue:34.0 / 255.0 alpha:1.0];
}

static NSColor *sf_phase_border_color(uint8_t phase) {
    switch (phase) {
        case 4:
            return [NSColor colorWithSRGBRed:0xFF / 255.0 green:0x4F / 255.0 blue:0x2B / 255.0 alpha:1.0];
        case 5:
            return [NSColor colorWithSRGBRed:0x34 / 255.0 green:0xD3 / 255.0 blue:0x99 / 255.0 alpha:1.0];
        case 6:
            return [NSColor colorWithSRGBRed:0xF4 / 255.0 green:0x3F / 255.0 blue:0x5E / 255.0 alpha:1.0];
        default:
            return sf_gold_color();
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

static CGPathRef sf_create_rounded_rect_path(CGRect rect, CGFloat radius) {
    CGFloat maxR = MIN(rect.size.width, rect.size.height) * 0.5;
    CGFloat clampedR = MAX(0.0, MIN(radius, maxR));
    return CGPathCreateWithRoundedRect(rect, clampedR, clampedR, NULL);
}

static SfViewBasis sf_view_basis(CGFloat yaw, CGFloat pitch) {
    SfViewBasis v;
    v.cY = cos(yaw);
    v.sY = sin(yaw);
    v.cP = cos(pitch);
    v.sP = sin(pitch);
    return v;
}

static CGPoint sf_project_svg_to_ca(SfViewBasis v, CGFloat x, CGFloat y, CGFloat z, CGFloat sliceScale, CGFloat rollRad, CGFloat lift) {
    CGFloat bx = 50.0 + (x - 50.0) * sliceScale;
    CGFloat by = 50.0 + (y - 50.0) * sliceScale;
    CGFloat dx = bx - 50.0;
    CGFloat dy = by - 50.0;

    CGFloat sx = 50.0 + v.cY * dx + v.sY * z;
    CGFloat sy = 50.0 + v.sY * v.sP * dx + v.cP * dy - v.cY * v.sP * z;

    CGFloat rx = sx - 50.0;
    CGFloat ry = sy - 50.0;
    CGFloat cr = cos(rollRad);
    CGFloat sr = sin(rollRad);
    CGFloat fx = 50.0 + cr * rx - sr * ry;
    CGFloat fy = 50.0 + sr * rx + cr * ry + lift;

    CGFloat scale = kBotSize / 100.0;
    return CGPointMake(kBotOffsetX + (fx - 50.0) * scale, kBotOffsetY + (50.0 - fy) * scale);
}

static CGPathRef sf_create_projected_byeol_path(SfViewBasis v, CGFloat z, CGFloat sliceScale, CGFloat rollRad, CGFloat lift) {
    CGMutablePathRef p = CGPathCreateMutable();
    CGPoint p0 = sf_project_svg_to_ca(v, 46.0, 11.0, z, sliceScale, rollRad, lift);
    CGPoint topCtrl = sf_project_svg_to_ca(v, 50.0, 6.2, z, sliceScale, rollRad, lift);
    CGPoint p1 = sf_project_svg_to_ca(v, 54.0, 11.0, z, sliceScale, rollRad, lift);
    CGPoint w1 = sf_project_svg_to_ca(v, 63.0, 37.0, z, sliceScale, rollRad, lift);
    CGPoint p2 = sf_project_svg_to_ca(v, 89.0, 46.0, z, sliceScale, rollRad, lift);
    CGPoint rightCtrl = sf_project_svg_to_ca(v, 93.8, 50.0, z, sliceScale, rollRad, lift);
    CGPoint p3 = sf_project_svg_to_ca(v, 89.0, 54.0, z, sliceScale, rollRad, lift);
    CGPoint w2 = sf_project_svg_to_ca(v, 63.0, 63.0, z, sliceScale, rollRad, lift);
    CGPoint p4 = sf_project_svg_to_ca(v, 54.0, 89.0, z, sliceScale, rollRad, lift);
    CGPoint botCtrl = sf_project_svg_to_ca(v, 50.0, 93.8, z, sliceScale, rollRad, lift);
    CGPoint p5 = sf_project_svg_to_ca(v, 46.0, 89.0, z, sliceScale, rollRad, lift);
    CGPoint w3 = sf_project_svg_to_ca(v, 37.0, 63.0, z, sliceScale, rollRad, lift);
    CGPoint p6 = sf_project_svg_to_ca(v, 11.0, 54.0, z, sliceScale, rollRad, lift);
    CGPoint leftCtrl = sf_project_svg_to_ca(v, 6.2, 50.0, z, sliceScale, rollRad, lift);
    CGPoint p7 = sf_project_svg_to_ca(v, 11.0, 46.0, z, sliceScale, rollRad, lift);
    CGPoint w4 = sf_project_svg_to_ca(v, 37.0, 37.0, z, sliceScale, rollRad, lift);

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

static CGPathRef sf_create_projected_pill_path(SfViewBasis v, CGFloat cx, CGFloat cy, CGFloat w, CGFloat h, CGFloat z, CGFloat rollRad, CGFloat lift) {
    CGFloat hw = w * 0.5;
    CGFloat hh = h * 0.5;
    CGFloat straight = MAX(0.0, hh - hw);
    CGMutablePathRef p = CGPathCreateMutable();
    const int steps = 20;
    for (int i = 0; i < steps; i++) {
        CGFloat a = ((CGFloat)i / (CGFloat)steps) * (CGFloat)(M_PI * 2.0);
        CGFloat px = cx + cos(a) * hw;
        CGFloat sa = sin(a);
        CGFloat py = cy + sa * hw + (sa >= 0.0 ? straight : -straight);
        CGPoint pt = sf_project_svg_to_ca(v, px, py, z, 1.0, rollRad, lift);
        if (i == 0) {
            CGPathMoveToPoint(p, NULL, pt.x, pt.y);
        } else {
            CGPathAddLineToPoint(p, NULL, pt.x, pt.y);
        }
    }
    CGPathCloseSubpath(p);
    return p;
}

static CGPathRef sf_create_projected_happy_arc(SfViewBasis v, CGFloat cx, CGFloat cy, CGFloat w, CGFloat h, CGFloat z, CGFloat rollRad, CGFloat lift) {
    CGFloat x0 = cx - 0.72 * w;
    CGFloat x1 = cx + 0.72 * w;
    CGFloat yb = cy + 0.10 * h;
    CGFloat yc = cy - 0.42 * h;
    CGPoint p0 = sf_project_svg_to_ca(v, x0, yb, z, 1.0, rollRad, lift);
    CGPoint pc = sf_project_svg_to_ca(v, cx, yc, z, 1.0, rollRad, lift);
    CGPoint p1 = sf_project_svg_to_ca(v, x1, yb, z, 1.0, rollRad, lift);
    CGMutablePathRef p = CGPathCreateMutable();
    CGPathMoveToPoint(p, NULL, p0.x, p0.y);
    CGPathAddQuadCurveToPoint(p, NULL, pc.x, pc.y, p1.x, p1.y);
    return p;
}

static double sf_noise01(uint32_t seed, int32_t n) {
    uint32_t h = seed ^ ((uint32_t)n * 0x9E3779B1u);
    h = (h ^ (h >> 16)) * 0x85EBCA6Bu;
    h = (h ^ (h >> 13)) * 0xC2B2AE35u;
    h ^= (h >> 16);
    return (double)h / 4294967296.0;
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
                double val = sin(M_PI * phase);
                if (val > closed) {
                    closed = val;
                }
            }
        }
    }
    return (CGFloat)closed;
}

static void sf_render_bot_pose_tick(void) {
    if (!g_cursor_visible || g_window == nil || g_cursor_container == nil || g_bot_root == nil) {
        return;
    }

    CGPoint cursorNow = g_cursor_pos;
    if ([g_cursor_container animationForKey:@"sf.cursor.glide"] != nil) {
        CALayer *pres = g_cursor_container.presentationLayer;
        if (pres != nil) {
            cursorNow = pres.position;
        }
    }
    CGPoint faceLocal = CGPointMake(cursorNow.x + kBotOffsetX, cursorNow.y + kBotOffsetY);

    CGPoint targetLocal;
    if (g_has_gaze) {
        targetLocal = g_gaze_local;
    } else {
        NSPoint mouseScreen = [NSEvent mouseLocation];
        NSRect winFrame = g_window.frame;
        targetLocal = CGPointMake(mouseScreen.x - winFrame.origin.x, mouseScreen.y - winFrame.origin.y);
    }

    CGFloat dx = targetLocal.x - faceLocal.x;
    CGFloat dySvg = -(targetLocal.y - faceLocal.y);
    CGFloat dist = (CGFloat)hypot((double)dx, (double)dySvg);
    CGFloat goalX = 0.0;
    CGFloat goalY = 0.0;
    CGFloat goalW = 0.0;
    if (dist > 2.0) {
        goalW = MIN(1.0, dist / (dist + 64.0));
        goalX = (dx / dist) * goalW;
        goalY = (dySvg / dist) * goalW;
    }

    g_smooth_gx += (goalX - g_smooth_gx) * 0.24;
    g_smooth_gy += (goalY - g_smooth_gy) * 0.24;
    g_smooth_weight += (goalW - g_smooth_weight) * 0.24;

    double t = (double)(CACurrentMediaTime() - g_start_time);
    CGFloat sway = 1.0 - 0.7 * g_smooth_weight;
    CGFloat yaw = kBaseYaw + 0.06 * sway * sin(2.0 * M_PI * t / 6.1);
    CGFloat pitch = kBasePitch + 0.035 * sway * sin(2.0 * M_PI * t / 4.7 + 1.0);
    CGFloat rollDeg = 1.4 * sin(2.0 * M_PI * t / 5.3 + 2.0);
    CGFloat lift = -0.45 * (1.0 - cos(2.0 * M_PI * t / 3.4));
    CGFloat blink = sf_blink_closed(t);
    CGFloat squintL = 0.0;
    CGFloat squintR = 0.0;
    BOOL happy = (g_current_phase == 5);

    if (g_current_phase == 1) {
        yaw += 0.10 + 0.04 * sway * sin(2.0 * M_PI * t / 7.3);
        pitch += 0.07;
        rollDeg = -4.5 + 1.3 * sin(2.0 * M_PI * t / 4.1);
        squintL = 0.18;
        squintR = 0.28 + 0.08 * sin(2.0 * M_PI * t / 3.1);
    } else if (happy) {
        double p = fmod(t, 0.92) / 0.92;
        double air = 4.0 * p * (1.0 - p);
        lift = -3.0 * air;
        rollDeg = 4.2 * sin(2.0 * M_PI * t / 1.84);
        yaw += 0.10 * sin(2.0 * M_PI * t / 1.84 + 0.6);
    }

    yaw += g_smooth_weight * (g_smooth_gx * kLookYaw - kBaseYaw);
    pitch += g_smooth_weight * (-g_smooth_gy * kLookPitch - kBasePitch * 0.5);

    SfViewBasis v = sf_view_basis(yaw, pitch);
    CGFloat rollRad = rollDeg * (CGFloat)(M_PI / 180.0);

    [CATransaction begin];
    [CATransaction setDisableActions:YES];

    for (int i = 0; i < SF_SLICE_COUNT; i++) {
        CGFloat u = -1.0 + 2.0 * ((CGFloat)i / (CGFloat)(SF_SLICE_COUNT - 1));
        CGFloat z = u * kHalfDepth;
        CGFloat fillet = 1.0 - 0.08 * (1.0 - sqrt(MAX(0.0, 1.0 - u * u)));
        CGPathRef sp = sf_create_projected_byeol_path(v, z, fillet, rollRad, lift);
        g_body_slices[i].path = sp;
        CGPathRelease(sp);
    }

    CGFloat eyeZ = kHalfDepth + kEyeLift;
    CGFloat eyeGx = g_smooth_gx * kLookEyes * kGazeMaxX;
    CGFloat eyeGy = g_smooth_gy * kLookEyes * kGazeMaxY;
    CGFloat leftX = kEyeCenterX - kEyeSpacing * 0.5 + eyeGx;
    CGFloat rightX = kEyeCenterX + kEyeSpacing * 0.5 + eyeGx;
    CGFloat baseY = kEyeCenterY + eyeGy;
    CGColorRef inkCG = sf_dark_ink_color().CGColor;

    if (happy) {
        CGFloat strokeW = (0.60 * kEyeW) * (kBotSize / 100.0);
        CGPathRef lp = sf_create_projected_happy_arc(v, leftX, baseY, kEyeW, kEyeH, eyeZ, rollRad, lift);
        CGPathRef rp = sf_create_projected_happy_arc(v, rightX, baseY, kEyeW, kEyeH, eyeZ, rollRad, lift);
        g_eye_left.fillColor = NULL;
        g_eye_left.strokeColor = inkCG;
        g_eye_left.lineWidth = strokeW;
        g_eye_left.lineCap = kCALineCapRound;
        g_eye_left.path = lp;
        g_eye_right.fillColor = NULL;
        g_eye_right.strokeColor = inkCG;
        g_eye_right.lineWidth = strokeW;
        g_eye_right.lineCap = kCALineCapRound;
        g_eye_right.path = rp;
        CGPathRelease(lp);
        CGPathRelease(rp);
    } else {
        CGFloat openL = MAX(kEyeW * 0.38, kEyeH * (1.0 - MAX(blink, squintL)));
        CGFloat openR = MAX(kEyeW * 0.38, kEyeH * (1.0 - MAX(blink, squintR)));
        CGFloat shiftL = (kEyeH - openL) * 0.18;
        CGFloat shiftR = (kEyeH - openR) * 0.18;
        CGPathRef lp = sf_create_projected_pill_path(v, leftX, baseY + shiftL, kEyeW, openL, eyeZ, rollRad, lift);
        CGPathRef rp = sf_create_projected_pill_path(v, rightX, baseY + shiftR, kEyeW, openR, eyeZ, rollRad, lift);
        g_eye_left.fillColor = inkCG;
        g_eye_left.strokeColor = NULL;
        g_eye_left.lineWidth = 0.0;
        g_eye_left.path = lp;
        g_eye_right.fillColor = inkCG;
        g_eye_right.strokeColor = NULL;
        g_eye_right.lineWidth = 0.0;
        g_eye_right.path = rp;
        CGPathRelease(lp);
        CGPathRelease(rp);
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
                                                         sf_render_bot_pose_tick();
                                                     }];
    [[NSRunLoop mainRunLoop] addTimer:g_gaze_timer forMode:NSRunLoopCommonModes];
}

static void sf_trigger_bot_click_pop(void) {
    if (g_bot_root == nil) {
        return;
    }
    CAKeyframeAnimation *pop = [CAKeyframeAnimation animationWithKeyPath:@"transform.scale"];
    pop.values = @[@(1.0), @(0.88), @(1.12), @(1.0)];
    pop.keyTimes = @[@(0.0), @(0.22), @(0.62), @(1.0)];
    pop.duration = 0.24;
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
    ring.transform = CATransform3DMakeScale(2.2, 2.2, 1.0);
    ring.contentsScale = scale;
    CGPathRef circlePath = CGPathCreateWithEllipseInRect(circleRect, NULL);
    ring.path = circlePath;
    CGPathRelease(circlePath);
    return ring;
}

static CAAnimationGroup *sf_make_ripple_group(void) {
    CAMediaTimingFunction *easeOut = [CAMediaTimingFunction functionWithControlPoints:0.16f :1.0f :0.30f :1.0f];

    CABasicAnimation *scaleAnim = [CABasicAnimation animationWithKeyPath:@"transform.scale"];
    scaleAnim.fromValue = @(0.28);
    scaleAnim.toValue = @(2.1);
    scaleAnim.duration = 0.34;
    scaleAnim.timingFunction = easeOut;

    CABasicAnimation *opacityAnim = [CABasicAnimation animationWithKeyPath:@"opacity"];
    opacityAnim.fromValue = @(0.82);
    opacityAnim.toValue = @(0.0);
    opacityAnim.duration = 0.34;
    opacityAnim.timingFunction = easeOut;

    CAAnimationGroup *group = [CAAnimationGroup animation];
    group.animations = @[scaleAnim, opacityAnim];
    group.duration = 0.34;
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

    CAShapeLayer *ring = sf_make_ripple_ring(14.0, 2.0, phaseCG, center, scale);
    [CATransaction begin];
    [CATransaction setDisableActions:YES];
    [g_ripple_container addSublayer:ring];
    [CATransaction commit];

    [CATransaction begin];
    [CATransaction setCompletionBlock:^{
        [ring removeFromSuperlayer];
    }];
    [ring addAnimation:sf_make_ripple_group() forKey:@"sf.ripple"];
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
    pulse.fromValue = @(0.52);
    pulse.toValue = @(0.92);
    pulse.duration = 1.4;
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
    g_border_layer.lineWidth = 2.5;
    g_border_layer.shadowRadius = 7.0;
    g_border_layer.shadowOpacity = 0.50f;
    g_border_layer.shadowOffset = CGSizeZero;
    g_border_layer.contentsScale = scale;
    [root addSublayer:g_border_layer];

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
    g_bot_root.shadowColor = [NSColor blackColor].CGColor;
    g_bot_root.shadowOpacity = 0.24f;
    g_bot_root.shadowRadius = 6.0;
    g_bot_root.shadowOffset = CGSizeMake(0.0, -2.5);
    g_bot_root.contentsScale = scale;

    CGColorRef goldCG = sf_gold_color().CGColor;
    for (int i = 0; i < SF_SLICE_COUNT; i++) {
        CAShapeLayer *slice = [CAShapeLayer layer];
        slice.fillColor = goldCG;
        slice.strokeColor = NULL;
        slice.contentsScale = scale;
        g_body_slices[i] = slice;
        [g_bot_root addSublayer:slice];
    }

    g_eye_left = [CAShapeLayer layer];
    g_eye_left.fillColor = sf_dark_ink_color().CGColor;
    g_eye_left.strokeColor = NULL;
    g_eye_left.contentsScale = scale;
    [g_bot_root addSublayer:g_eye_left];

    g_eye_right = [CAShapeLayer layer];
    g_eye_right.fillColor = sf_dark_ink_color().CGColor;
    g_eye_right.strokeColor = NULL;
    g_eye_right.contentsScale = scale;
    [g_bot_root addSublayer:g_eye_right];

    [g_cursor_container addSublayer:g_bot_root];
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
    (void)has_window;
    (void)window_rect;
    (void)has_target;
    (void)target_rect;
    (void)label_utf8;
    (void)elapsed_ms;
    if (atomic_load(&g_should_quit)) {
        return;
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

        CGColorRef borderCG = sf_phase_border_color(phase).CGColor;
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
        g_border_layer.strokeColor = borderCG;
        g_border_layer.shadowColor = borderCG;
        CGRect borderRect = CGRectInset(bounds, 2.0, 2.0);
        if (borderRect.size.width > 0.0 && borderRect.size.height > 0.0) {
            CGPathRef borderPath = sf_create_rounded_rect_path(borderRect, 10.0);
            g_border_layer.path = borderPath;
            CGPathRelease(borderPath);
            g_border_layer.hidden = NO;
        } else {
            g_border_layer.hidden = YES;
        }

        g_ripple_container.frame = bounds;
        g_ripple_container.contentsScale = scale;
        g_cursor_container.contentsScale = scale;
        g_bot_root.contentsScale = scale;
        for (int i = 0; i < SF_SLICE_COUNT; i++) {
            g_body_slices[i].contentsScale = scale;
            g_body_slices[i].fillColor = botBodyCG;
        }
        g_eye_left.contentsScale = scale;
        g_eye_right.contentsScale = scale;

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
            sf_render_bot_pose_tick();
            sf_ensure_gaze_timer();
        }
        if (shouldRipple) {
            sf_trigger_bot_click_pop();
            sf_trigger_click_ripple(cursorLocal, borderCG, scale);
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
