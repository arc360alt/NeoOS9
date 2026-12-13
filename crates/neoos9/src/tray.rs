//! The system tray, after the freedesktop "System Tray" (XEmbed) protocol:
//! applications' status icons are embedded in the menu bar or the Control
//! Strip.

use neoui::x::X;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::wrapper::ConnectionExt as _;

const REQUEST_DOCK: u32 = 0;
const XEMBED_EMBEDDED_NOTIFY: u32 = 0;
const XEMBED_MAPPED: u32 = 1;

pub struct Icon {
    pub client: Window,
    pub container: Window,
    pub mapped: bool,
    pos: Option<(i32, i32)>,
}

pub struct Tray {
    owner: Window,
    sel: Atom,
    opcode: Atom,
    xembed: Atom,
    xembed_info: Atom,
    host: Window,
    /// Icon size, physical pixels.
    size: i32,
    bg: u32,
    pub icons: Vec<Icon>,
}

fn atom(x: &X, name: &str) -> Atom {
    x.conn.intern_atom(false, name.as_bytes()).ok().and_then(|c| c.reply().ok()).map(|r| r.atom).unwrap_or(0)
}

impl Tray {
    /// Become the screen's tray. None if another program already is.
    pub fn start(x: &X, host: Window, size: i32, bg: u32) -> Option<Tray> {
        let sel = atom(x, &format!("_NET_SYSTEM_TRAY_S{}", x.screen_num));
        let existing = x.conn.get_selection_owner(sel).ok()?.reply().ok()?.owner;
        if existing != 0 {
            eprintln!("neoos9: another system tray is running; tray icons stay there");
            return None;
        }
        let owner = x.conn.generate_id().ok()?;
        x.conn
            .create_window(0, owner, x.root, -1, -1, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new().override_redirect(1).event_mask(EventMask::STRUCTURE_NOTIFY))
            .ok()?;
        let orient = atom(x, "_NET_SYSTEM_TRAY_ORIENTATION");
        let visual = atom(x, "_NET_SYSTEM_TRAY_VISUAL");
        let _ = x.conn.change_property32(PropMode::REPLACE, owner, orient, AtomEnum::CARDINAL, &[0]);
        let _ = x.conn.change_property32(PropMode::REPLACE, owner, visual, AtomEnum::VISUALID, &[x.visual]);
        let _ = x.conn.set_selection_owner(owner, sel, x11rb::CURRENT_TIME);
        if x.conn.get_selection_owner(sel).ok()?.reply().ok()?.owner != owner {
            let _ = x.conn.destroy_window(owner);
            return None;
        }
        // Tell waiting applications that a tray is here.
        let manager = atom(x, "MANAGER");
        let ev = ClientMessageEvent::new(32, x.root, manager, [x11rb::CURRENT_TIME, sel, owner, 0, 0]);
        let _ = x.conn.send_event(false, x.root, EventMask::STRUCTURE_NOTIFY, ev);
        x.flush();
        Some(Tray { owner, sel, opcode: atom(x, "_NET_SYSTEM_TRAY_OPCODE"), xembed: atom(x, "_XEMBED"), xembed_info: atom(x, "_XEMBED_INFO"), host, size, bg, icons: vec![] })
    }

    /// Icons that want to be seen.
    pub fn visible(&self) -> usize {
        self.icons.iter().filter(|i| i.mapped).count()
    }

    fn info_mapped(&self, x: &X, w: Window) -> bool {
        let v = x.get_prop_u32s(w, self.xembed_info, self.xembed_info);
        v.get(1).map(|f| f & XEMBED_MAPPED != 0).unwrap_or(true)
    }

    fn dock(&mut self, x: &X, client: Window) {
        if client == 0 || self.icons.iter().any(|i| i.client == client) {
            return;
        }
        let Ok(Ok(geo)) = x.conn.get_geometry(client).map(|c| c.reply()) else { return };
        let container = match x.conn.generate_id() {
            Ok(id) => id,
            Err(_) => return,
        };
        let s = self.size as u16;
        let _ = x.conn.create_window(x.depth, container, self.host, -100, -100, s, s, 0, WindowClass::INPUT_OUTPUT, x.visual, &CreateWindowAux::new().background_pixel(self.bg));
        let _ = x.conn.change_window_attributes(client, &ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY | EventMask::PROPERTY_CHANGE));
        if geo.depth == x.depth {
            let _ = x.conn.change_window_attributes(client, &ChangeWindowAttributesAux::new().background_pixmap(u32::from(BackPixmap::PARENT_RELATIVE)));
        }
        let _ = x.conn.change_save_set(SetMode::INSERT, client);
        let _ = x.conn.reparent_window(client, container, 0, 0);
        let _ = x.conn.configure_window(client, &ConfigureWindowAux::new().x(0).y(0).width(s as u32).height(s as u32));
        let v = x.get_prop_u32s(client, self.xembed_info, self.xembed_info);
        let version = 0u32.min(v.first().copied().unwrap_or(0));
        let ev = ClientMessageEvent::new(32, client, self.xembed, [x11rb::CURRENT_TIME, XEMBED_EMBEDDED_NOTIFY, 0, container, version]);
        let _ = x.conn.send_event(false, client, EventMask::NO_EVENT, ev);
        let mapped = self.info_mapped(x, client);
        let _ = x.conn.map_window(client);
        self.icons.push(Icon { client, container, mapped, pos: None });
        x.flush();
    }

    fn remove(&mut self, x: &X, i: usize, destroyed: bool) {
        let ic = self.icons.remove(i);
        if !destroyed {
            let _ = x.conn.unmap_window(ic.client);
            let _ = x.conn.reparent_window(ic.client, x.root, 0, 0);
            let _ = x.conn.change_save_set(SetMode::DELETE, ic.client);
        }
        let _ = x.conn.destroy_window(ic.container);
        x.flush();
    }

    /// Handle an event. Some(true) when the icons changed (lay them out
    /// again), Some(false) when it was ours but changed nothing, None when it
    /// was not ours.
    pub fn handle(&mut self, x: &X, ev: &Event) -> Option<bool> {
        match ev {
            Event::ClientMessage(e) if e.window == self.owner && e.type_ == self.opcode => {
                let d = e.data.as_data32();
                if d[1] == REQUEST_DOCK {
                    self.dock(x, d[2]);
                    return Some(true);
                }
                Some(false)
            }
            Event::DestroyNotify(e) => {
                let i = self.icons.iter().position(|i| i.client == e.window)?;
                self.remove(x, i, true);
                Some(true)
            }
            Event::ReparentNotify(e) => {
                let i = self.icons.iter().position(|i| i.client == e.window)?;
                if e.parent != self.icons[i].container {
                    let c = self.icons.remove(i).container;
                    let _ = x.conn.destroy_window(c);
                    x.flush();
                    return Some(true);
                }
                Some(false)
            }
            Event::PropertyNotify(e) if e.atom == self.xembed_info => {
                let i = self.icons.iter().position(|i| i.client == e.window)?;
                let m = self.info_mapped(x, e.window);
                if m != self.icons[i].mapped {
                    self.icons[i].mapped = m;
                    self.icons[i].pos = None;
                    return Some(true);
                }
                Some(false)
            }
            Event::ConfigureNotify(e) => {
                let ic = self.icons.iter().find(|i| i.client == e.window)?;
                // Icons keep the size we give them.
                if e.width as i32 != self.size || e.height as i32 != self.size || e.x != 0 || e.y != 0 {
                    let s = self.size as u32;
                    let _ = x.conn.configure_window(ic.client, &ConfigureWindowAux::new().x(0).y(0).width(s).height(s));
                    x.flush();
                }
                Some(false)
            }
            Event::SelectionClear(e) if e.selection == self.sel => {
                // Another tray took over.
                while !self.icons.is_empty() {
                    self.remove(x, 0, false);
                }
                Some(true)
            }
            Event::MapNotify(e) if self.icons.iter().any(|i| i.client == e.window) => Some(false),
            Event::UnmapNotify(e) if self.icons.iter().any(|i| i.client == e.window) => Some(false),
            _ => None,
        }
    }

    /// Move every icon into `host` (the menu bar or the Control Strip).
    pub fn set_host(&mut self, x: &X, host: Window, size: i32, bg: u32) {
        if host == self.host && size == self.size && bg == self.bg {
            return;
        }
        self.host = host;
        self.size = size;
        self.bg = bg;
        for ic in &mut self.icons {
            let _ = x.conn.reparent_window(ic.container, host, -100, -100);
            let _ = x.conn.change_window_attributes(ic.container, &ChangeWindowAttributesAux::new().background_pixel(bg));
            let _ = x.conn.configure_window(ic.container, &ConfigureWindowAux::new().width(size as u32).height(size as u32));
            let _ = x.conn.configure_window(ic.client, &ConfigureWindowAux::new().x(0).y(0).width(size as u32).height(size as u32));
            ic.pos = None;
        }
        x.flush();
    }

    pub fn host(&self) -> Window {
        self.host
    }

    /// Place the visible icons at `pos` (physical, in the host); hide the rest.
    pub fn place(&mut self, x: &X, pos: &[(i32, i32)]) {
        let mut k = 0;
        let mut any = false;
        for ic in &mut self.icons {
            let want = if ic.mapped { pos.get(k).copied() } else { None };
            if ic.mapped {
                k += 1;
            }
            if want == ic.pos {
                continue;
            }
            any = true;
            match want {
                Some((px, py)) => {
                    let _ = x.conn.configure_window(ic.container, &ConfigureWindowAux::new().x(px).y(py));
                    if ic.pos.is_none() {
                        let _ = x.conn.map_window(ic.container);
                    }
                }
                None => {
                    let _ = x.conn.unmap_window(ic.container);
                }
            }
            ic.pos = want;
        }
        if any {
            x.flush();
        }
    }
}
