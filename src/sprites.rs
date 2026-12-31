//! sprites.rs — Embeds ALL 81 PNG assets directly inside the standalone
//! executable via `include_bytes!` (zero runtime `assets/` folder dependency,
//! zero image modification or recompression) and decodes the 79 animation
//! sprites into premultiplied BGRA Win32 HBITMAPs on a uniform bottom-aligned canvas.

use std::collections::HashMap;

use image::RgbaImage;
use windows::Win32::Graphics::Gdi::{
    CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
    HDC,
};

pub const TOP_PADDING: i32 = 26;
pub const SPRITE_BASE_HEIGHT: i32 = 160;

/// Exact original reference PNGs preserved verbatim inside the binary (all 81 PNGs).
pub const EMBEDDED_CHARACTER_FULL: &[u8] = include_bytes!("../assets/sprites/character_full.png");
pub const EMBEDDED_CHARACTER_LARGE: &[u8] = include_bytes!("../assets/sprites/character_large.png");

const EMBEDDED_SPRITES: &[(&str, &[u8])] = &[
    // Idle (2)
    ("idle", include_bytes!("../assets/sprites/idle.png")),
    ("idle_blink", include_bytes!("../assets/sprites/idle_blink.png")),
    // Walking (8)
    ("walk_right_0", include_bytes!("../assets/sprites/walk_right_0.png")),
    ("walk_right_1", include_bytes!("../assets/sprites/walk_right_1.png")),
    ("walk_right_2", include_bytes!("../assets/sprites/walk_right_2.png")),
    ("walk_right_3", include_bytes!("../assets/sprites/walk_right_3.png")),
    ("walk_left_0", include_bytes!("../assets/sprites/walk_left_0.png")),
    ("walk_left_1", include_bytes!("../assets/sprites/walk_left_1.png")),
    ("walk_left_2", include_bytes!("../assets/sprites/walk_left_2.png")),
    ("walk_left_3", include_bytes!("../assets/sprites/walk_left_3.png")),
    // Reading (8)
    ("read_main", include_bytes!("../assets/sprites/read_main.png")),
    ("read_turn_0", include_bytes!("../assets/sprites/read_turn_0.png")),
    ("read_turn_1", include_bytes!("../assets/sprites/read_turn_1.png")),
    ("read_blink", include_bytes!("../assets/sprites/read_blink.png")),
    ("read_think", include_bytes!("../assets/sprites/read_think.png")),
    ("read_focus", include_bytes!("../assets/sprites/read_focus.png")),
    ("read_hug", include_bytes!("../assets/sprites/read_hug.png")),
    ("read_yawn", include_bytes!("../assets/sprites/read_yawn.png")),
    // Sleeping (8)
    ("sleep_sit_hand", include_bytes!("../assets/sprites/sleep_sit_hand.png")),
    ("sleep_sit_pillow", include_bytes!("../assets/sprites/sleep_sit_pillow.png")),
    ("sleep_lie_side", include_bytes!("../assets/sprites/sleep_lie_side.png")),
    ("sleep_lie_stomach", include_bytes!("../assets/sprites/sleep_lie_stomach.png")),
    ("sleep_sit_lean", include_bytes!("../assets/sprites/sleep_sit_lean.png")),
    ("sleep_beanbag", include_bytes!("../assets/sprites/sleep_beanbag.png")),
    ("sleep_sit_knees", include_bytes!("../assets/sprites/sleep_sit_knees.png")),
    ("sleep_lie_cat", include_bytes!("../assets/sprites/sleep_lie_cat.png")),
    // Crochet (8)
    ("crochet_work_0", include_bytes!("../assets/sprites/crochet_work_0.png")),
    ("crochet_work_1", include_bytes!("../assets/sprites/crochet_work_1.png")),
    ("crochet_work_2", include_bytes!("../assets/sprites/crochet_work_2.png")),
    ("crochet_work_3", include_bytes!("../assets/sprites/crochet_work_3.png")),
    ("crochet_inspect", include_bytes!("../assets/sprites/crochet_inspect.png")),
    ("crochet_oops", include_bytes!("../assets/sprites/crochet_oops.png")),
    ("crochet_rest", include_bytes!("../assets/sprites/crochet_rest.png")),
    ("crochet_show", include_bytes!("../assets/sprites/crochet_show.png")),
    // Programming (4)
    ("prog_type_0", include_bytes!("../assets/sprites/prog_type_0.png")),
    ("prog_type_1", include_bytes!("../assets/sprites/prog_type_1.png")),
    ("prog_focus", include_bytes!("../assets/sprites/prog_focus.png")),
    ("prog_think", include_bytes!("../assets/sprites/prog_think.png")),
    // Studying (6)
    ("study_write_0", include_bytes!("../assets/sprites/study_write_0.png")),
    ("study_write_1", include_bytes!("../assets/sprites/study_write_1.png")),
    ("study_watch", include_bytes!("../assets/sprites/study_watch.png")),
    ("study_think", include_bytes!("../assets/sprites/study_think.png")),
    ("study_turn", include_bytes!("../assets/sprites/study_turn.png")),
    ("study_stretch", include_bytes!("../assets/sprites/study_stretch.png")),
    // Watching (6)
    ("watch_idle", include_bytes!("../assets/sprites/watch_idle.png")),
    ("watch_reach", include_bytes!("../assets/sprites/watch_reach.png")),
    ("watch_hold", include_bytes!("../assets/sprites/watch_hold.png")),
    ("watch_eat", include_bytes!("../assets/sprites/watch_eat.png")),
    ("watch_react", include_bytes!("../assets/sprites/watch_react.png")),
    ("watch_chew", include_bytes!("../assets/sprites/watch_chew.png")),
    // Dancing (6)
    ("dance_0", include_bytes!("../assets/sprites/dance_0.png")),
    ("dance_1", include_bytes!("../assets/sprites/dance_1.png")),
    ("dance_2", include_bytes!("../assets/sprites/dance_2.png")),
    ("dance_3", include_bytes!("../assets/sprites/dance_3.png")),
    ("dance_4", include_bytes!("../assets/sprites/dance_4.png")),
    ("dance_5", include_bytes!("../assets/sprites/dance_5.png")),
    // Gaming (6)
    ("game_focus", include_bytes!("../assets/sprites/game_focus.png")),
    ("game_lean", include_bytes!("../assets/sprites/game_lean.png")),
    ("game_win_0", include_bytes!("../assets/sprites/game_win_0.png")),
    ("game_lose", include_bytes!("../assets/sprites/game_lose.png")),
    ("game_win_1", include_bytes!("../assets/sprites/game_win_1.png")),
    ("game_relax", include_bytes!("../assets/sprites/game_relax.png")),
    // Falling (6)
    ("fall_0_hang", include_bytes!("../assets/sprites_falling/fall_0_hang.png")),
    ("fall_1_slip", include_bytes!("../assets/sprites_falling/fall_1_slip.png")),
    ("fall_2_fall", include_bytes!("../assets/sprites_falling/fall_2_fall.png")),
    ("fall_3_descend", include_bytes!("../assets/sprites_falling/fall_3_descend.png")),
    ("fall_4_land", include_bytes!("../assets/sprites_falling/fall_4_land.png")),
    ("fall_5_recover", include_bytes!("../assets/sprites_falling/fall_5_recover.png")),
    // Angry (7)
    ("angry_0_mild", include_bytes!("../assets/sprites/angry/angry_0_mild.png")),
    ("angry_1_irritated", include_bytes!("../assets/sprites/angry/angry_1_irritated.png")),
    ("angry_2_angry", include_bytes!("../assets/sprites/angry/angry_2_angry.png")),
    ("angry_3_very_angry", include_bytes!("../assets/sprites/angry/angry_3_very_angry.png")),
    ("angry_4_furious", include_bytes!("../assets/sprites/angry/angry_4_furious.png")),
    ("angry_5_sulking", include_bytes!("../assets/sprites/angry/angry_5_sulking.png")),
    ("angry_6_calming", include_bytes!("../assets/sprites/angry/angry_6_calming.png")),
    // Curiosity (4)
    ("curiosity_0_screen", include_bytes!("../assets/sprites/curiosity/curiosity_0_screen.png")),
    ("curiosity_1_lean", include_bytes!("../assets/sprites/curiosity/curiosity_1_lean.png")),
    ("curiosity_2_user", include_bytes!("../assets/sprites/curiosity/curiosity_2_user.png")),
    ("curiosity_3_glance", include_bytes!("../assets/sprites/curiosity/curiosity_3_glance.png")),
];

pub const TOTAL_EMBEDDED_PNG_COUNT: usize = 81;

pub struct SpriteBitmap {
    pub hbitmap: HBITMAP,
    pub width: i32,
    pub height: i32,
}

impl Drop for SpriteBitmap {
    fn drop(&mut self) {
        if !self.hbitmap.0.is_null() {
            unsafe {
                let _ = DeleteObject(self.hbitmap);
            }
        }
    }
}

pub struct SpriteBank {
    pub sprites: HashMap<String, SpriteBitmap>,
    pub canvas_w: i32,
    pub canvas_h: i32,
}

impl SpriteBank {
    pub fn get(&self, key: &str) -> &SpriteBitmap {
        self.sprites
            .get(key)
            .or_else(|| self.sprites.get("idle"))
            .expect("idle sprite must be loaded")
    }

    pub fn load_all() -> Result<Self, String> {
        let mut loaded_imgs: Vec<(&'static str, RgbaImage)> = Vec::with_capacity(EMBEDDED_SPRITES.len());
        let mut max_w: i32 = 52;
        let mut max_h: i32 = SPRITE_BASE_HEIGHT;

        for &(key, bytes) in EMBEDDED_SPRITES {
            let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
                .map_err(|e| format!("Failed to decode embedded sprite {key}: {e}"))?
                .to_rgba8();
            max_w = max_w.max(img.width() as i32);
            max_h = max_h.max(img.height() as i32);
            loaded_imgs.push((key, img));
        }

        let canvas_w = max_w;
        let canvas_h = max_h + TOP_PADDING;

        let mut sprites = HashMap::with_capacity(loaded_imgs.len());
        for (key, img) in loaded_imgs {
            let bmp = build_premultiplied_hbitmap(&img, canvas_w, canvas_h)?;
            sprites.insert(key.to_string(), bmp);
        }

        Ok(Self {
            sprites,
            canvas_w,
            canvas_h,
        })
    }
}

fn build_premultiplied_hbitmap(img: &RgbaImage, canvas_w: i32, canvas_h: i32) -> Result<SpriteBitmap, String> {
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: canvas_w,
            biHeight: -canvas_h, // top-down DIB
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut bits_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
    let hbitmap = unsafe {
        CreateDIBSection(HDC::default(), &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0)
            .map_err(|e| format!("CreateDIBSection failed: {e}"))?
    };

    let total_bytes = (canvas_w * canvas_h * 4) as usize;
    let dst = unsafe { std::slice::from_raw_parts_mut(bits_ptr as *mut u8, total_bytes) };
    dst.fill(0);

    let iw = img.width() as i32;
    let ih = img.height() as i32;
    let x_offset = (canvas_w - iw) / 2;
    let y_offset = canvas_h - ih; // bottom-aligned feet

    for y in 0..ih {
        let dy = y + y_offset;
        if dy < 0 || dy >= canvas_h {
            continue;
        }
        for x in 0..iw {
            let dx = x + x_offset;
            if dx < 0 || dx >= canvas_w {
                continue;
            }
            let p = img.get_pixel(x as u32, y as u32).0;
            let a = p[3] as u32;
            let idx = ((dy * canvas_w + dx) * 4) as usize;
            // Premultiplied BGRA for Win32 UpdateLayeredWindow
            dst[idx] = ((p[2] as u32 * a) / 255) as u8;
            dst[idx + 1] = ((p[1] as u32 * a) / 255) as u8;
            dst[idx + 2] = ((p[0] as u32 * a) / 255) as u8;
            dst[idx + 3] = a as u8;
        }
    }

    Ok(SpriteBitmap {
        hbitmap,
        width: canvas_w,
        height: canvas_h,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_all_81_png_assets_embedded() {
        assert_eq!(EMBEDDED_SPRITES.len() + 2, TOTAL_EMBEDDED_PNG_COUNT);
        assert!(!EMBEDDED_CHARACTER_FULL.is_empty());
        assert!(!EMBEDDED_CHARACTER_LARGE.is_empty());
        for &(key, bytes) in EMBEDDED_SPRITES {
            assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"), "{key} is not a valid PNG");
        }
    }
}
