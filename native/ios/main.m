#import <UIKit/UIKit.h>
extern void wm_main(void);

void wm_tap(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        static UIImpactFeedbackGenerator *impact;
        if (!impact) {
            impact = [[UIImpactFeedbackGenerator alloc] initWithStyle:UIImpactFeedbackStyleLight];
        }
        [impact impactOccurredWithIntensity:0.58];
        [impact prepare];
    });
}

int main(int argc, char **argv) {
    @autoreleasepool {
        // Winit owns UIApplicationMain and installs its own event loop.
        wm_main();
    }
    return 0;
}
