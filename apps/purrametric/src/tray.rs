use std::sync::Arc;

use anyhow::Result;
use futures::channel::mpsc::UnboundedSender;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::app::AppEvent;

/// The id of the icon in app.rc.
const APP_ICON: u16 = 1;

/// Has to be made on the thread that runs the windows.
pub fn create(events: UnboundedSender<AppEvent>) -> Result<TrayIcon> {
    let open = MenuItem::with_id("open", "Open Purrametric", true, None);
    let quit = MenuItem::with_id("quit", "Quit", true, None);
    let menu = Menu::new();
    menu.append_items(&[&open, &PredefinedMenuItem::separator(), &quit])?;

    let from_menu = events.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        let event = match event.id().0.as_str() {
            "open" => AppEvent::ShowWindow,
            _ => AppEvent::Quit,
        };
        let _ = from_menu.unbounded_send(event);
    })));
    TrayIconEvent::set_event_handler(Some(move |event| {
        let event = match event {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                rect,
                ..
            } => AppEvent::TogglePopup {
                x: rect.position.x + f64::from(rect.size.width) / 2.0,
            },
            TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } => AppEvent::ShowWindow,
            _ => return,
        };
        let _ = events.unbounded_send(event);
    }));

    Ok(TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("Purrametric")
        .with_icon(Icon::from_resource(APP_ICON, None)?)
        .build()?)
}
