//! Puzzle: the sliding tile puzzle, with numbers or a picture.

use super::common_menu;
use neoui::{App, Cx, Key, Menu, MenuItem, Ui, WinId, WindowSpec};
use platinum::widgets as pw;
use platinum::{font, gray, icons, Image, Rect, BLACK, WHITE};

const N: usize = 4;
const T: i32 = 36;

pub struct Puzzle {
    tiles: [u8; N * N],
    picture: bool,
    img: Image,
    moves: u32,
    solved_shown: bool,
}

pub fn run() {
    neoui::run("Puzzle", "NeoOS9-Puzzle", icons::icon("app-jigsaw", 32), |cx| {
        cx.open_window(WindowSpec::new("Puzzle", N as i32 * T + 8, N as i32 * T + 8).fixed().at(160, 110));
        let mut img = Image::filled(N as i32 * T, N as i32 * T, 0xFF99_99CC);
        let logo = icons::logo(N as i32 * T - 16);
        for y in 0..logo.h {
            for x in 0..logo.w {
                let p = logo.px[(y * logo.w + x) as usize];
                if p >> 24 > 0x80 {
                    img.px[((y + 8) * img.w + x + 8) as usize] = p | 0xFF00_0000;
                }
            }
        }
        let mut p = Puzzle { tiles: [0; N * N], picture: false, img, moves: 0, solved_shown: true };
        p.reset();
        p.shuffle();
        p
    });
}

impl Puzzle {
    fn reset(&mut self) {
        for i in 0..N * N {
            self.tiles[i] = ((i + 1) % (N * N)) as u8;
        }
    }
    fn hole(&self) -> usize {
        self.tiles.iter().position(|&t| t == 0).unwrap()
    }
    fn shuffle(&mut self) {
        // Random legal moves, so the puzzle stays solvable.
        let mut seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(7) | 1;
        let mut last = usize::MAX;
        for _ in 0..400 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let h = self.hole();
            let (hx, hy) = (h % N, h / N);
            let mut opts = vec![];
            if hx > 0 {
                opts.push(h - 1);
            }
            if hx < N - 1 {
                opts.push(h + 1);
            }
            if hy > 0 {
                opts.push(h - N);
            }
            if hy < N - 1 {
                opts.push(h + N);
            }
            opts.retain(|&o| o != last);
            let o = opts[(seed % opts.len() as u64) as usize];
            self.tiles.swap(h, o);
            last = h;
        }
        self.moves = 0;
        self.solved_shown = false;
    }
    fn solved(&self) -> bool {
        (0..N * N).all(|i| self.tiles[i] as usize == (i + 1) % (N * N))
    }
    /// Slide the tile at i (and any between it and the hole, in a line).
    fn slide(&mut self, i: usize) -> bool {
        let h = self.hole();
        let (ix, iy, hx, hy) = (i % N, i / N, h % N, h / N);
        if ix == hx && iy != hy {
            let step: i32 = if iy > hy { 1 } else { -1 };
            let mut y = hy as i32;
            while y != iy as i32 {
                let a = (y as usize) * N + hx;
                let b = ((y + step) as usize) * N + hx;
                self.tiles.swap(a, b);
                y += step;
            }
        } else if iy == hy && ix != hx {
            let step: i32 = if ix > hx { 1 } else { -1 };
            let mut x = hx as i32;
            while x != ix as i32 {
                let a = hy * N + x as usize;
                let b = hy * N + (x + step) as usize;
                self.tiles.swap(a, b);
                x += step;
            }
        } else {
            return false;
        }
        self.moves += 1;
        true
    }
}

impl App for Puzzle {
    fn ui(&mut self, ui: &mut Ui) {
        let o = 4;
        pw::sunken(ui.c, Rect::new(o - 1, o - 1, N as i32 * T + 2, N as i32 * T + 2), gray(8));
        let f = font::system();
        for i in 0..N * N {
            let t = self.tiles[i];
            let r = Rect::new(o + (i % N) as i32 * T, o + (i / N) as i32 * T, T, T);
            if t == 0 {
                ui.fill(r, gray(8));
                if ui.pressed_in(r) {
                    ui.cx.beep();
                }
                continue;
            }
            if self.picture {
                let src = (t as usize - 1) as i32;
                let (sx, sy) = ((src % N as i32) * T, (src / N as i32) * T);
                for y in 0..T {
                    for x in 0..T {
                        let p = self.img.px[((sy + y) * self.img.w + sx + x) as usize];
                        ui.c.put(r.x + x, r.y + y, p);
                    }
                }
                ui.c.bevel(r, WHITE, gray(5));
            } else {
                pw::bevel_button(ui.c, r, false);
                f.draw_centered(ui.c, r.x + T / 2, r.y + T / 2 + 5, &t.to_string(), BLACK);
            }
            if ui.pressed_in(r) {
                if self.slide(i) {
                    ui.changed();
                } else {
                    ui.cx.beep();
                }
            }
        }
        // Arrow keys move the tile next to the hole into it.
        for k in ui.keys() {
            let h = self.hole();
            let (hx, hy) = (h % N, h / N);
            let t = match k.key {
                Key::Left if hx < N - 1 => Some(h + 1),
                Key::Right if hx > 0 => Some(h - 1),
                Key::Up if hy < N - 1 => Some(h + N),
                Key::Down if hy > 0 => Some(h - N),
                _ => None,
            };
            if let Some(t) = t {
                self.slide(t);
            }
        }
        if self.solved() && !self.solved_shown && self.moves > 0 {
            self.solved_shown = true;
            let m = self.moves;
            ui.cx.beep();
            ui.cx.alert(Some(ui.win), "won", "note", "You solved the puzzle!", &format!("It took you {m} moves."), &["Play Again", "Done"]);
        }
    }

    fn menus(&mut self, _win: WinId) -> Vec<Menu> {
        vec![
            super::file_menu_close_quit(),
            Menu::new(
                "Puzzle",
                vec![
                    MenuItem::new("pz.shuffle", "Shuffle").key("R"),
                    MenuItem::new("pz.solve", "Solve"),
                    MenuItem::sep(),
                    MenuItem::new("pz.numbers", "Numbers").checked(!self.picture),
                    MenuItem::new("pz.picture", "Picture").checked(self.picture),
                ],
            ),
            super::help_menu("Puzzle"),
        ]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        match id {
            "pz.shuffle" => self.shuffle(),
            "pz.solve" => {
                self.reset();
                self.solved_shown = true;
            }
            "pz.numbers" => self.picture = false,
            "pz.picture" => self.picture = true,
            _ => {
                common_menu(cx, win, id, "Puzzle", "Put the tiles in order. Click a tile in the same row or column as the gap to slide it, or use the arrow keys.");
            }
        }
        cx.redraw_all();
    }

    fn alert_result(&mut self, cx: &mut Cx, tag: &str, button: usize) {
        if tag == "won" && button == 0 {
            self.shuffle();
            cx.redraw_all();
        }
    }

    fn close(&mut self, cx: &mut Cx, _win: WinId) {
        cx.quit();
    }
}
