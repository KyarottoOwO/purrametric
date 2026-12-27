use std::sync::Arc;

use anyhow::Result;
use futures::channel::mpsc::UnboundedSender;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::app::AppEvent;
use crate::screen::Area;

/// The id of the icon in app.rc.
const APP_ICON: u16 = 1;

/// Has to be made on the thread that runs the windows.
pub fn create(events: UnboundedSender<AppEvent>) -> Result<TrayIcon> {
    let open = MenuItem::with_id("open", "Open Purrametric", true, None);
    let settings = MenuItem::with_id("settings", "Settings", true, None);
    let quit = MenuItem::with_id("quit", "Quit", true, None);
    let menu = Menu::new();
    menu.append_items(&[&open, &settings, &PredefinedMenuItem::separator(), &quit])?;

    let from_menu = events.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        let event = match event.id().0.as_str() {
            "open" => AppEvent::ShowWindow,
            "settings" => AppEvent::ShowSettings,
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
            } => {
                let (left, top) = (rect.position.x as f32, rect.position.y as f32);
                AppEvent::TogglePopup(Area {
                    left,
                    top,
                    right: left + rect.size.width as f32,
                    bottom: top + rect.size.height as f32,
                })
            }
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
