#import <UIKit/UIKit.h>
#include <stdbool.h>

// Hushroom's own registration entry point (crates/hushroom-ios).
void hushroom_ios_register_app(void);
void hushroom_ios_notify_room_tap(const char *payload);

// gpui-mobile's FFI surface (libgpui_mobile.a, force-loaded alongside).
void gpui_ios_run_demo(void);
void gpui_ios_set_embedded(void);
void *gpui_ios_get_window(void);
void *gpui_ios_view_controller(void *window);
void gpui_ios_layout_view(void *window);
bool gpui_ios_request_frame(void *window);
void gpui_ios_set_frame_waker(void *window, void (*waker)(void *context), void *context);
void gpui_ios_did_become_active(void *app);
void gpui_ios_will_resign_active(void *app);
void gpui_ios_will_enter_foreground(void *app);
void gpui_ios_did_enter_background(void *app);
void gpui_ios_handle_open_url(void *nsstring);
