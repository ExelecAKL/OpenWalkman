#import <UIKit/UIKit.h>
extern void wm_main(void);
extern void wm_pause_ui_sounds(void);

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
        // Stop the short shared output even if winit no longer draws a frame.
        [[NSNotificationCenter defaultCenter]
            addObserverForName:UIApplicationWillResignActiveNotification
            object:nil queue:nil usingBlock:^(NSNotification *note) {
                wm_pause_ui_sounds();
            }];
        // Winit owns UIApplicationMain and installs its own event loop.
        wm_main();
    }
    return 0;
}
