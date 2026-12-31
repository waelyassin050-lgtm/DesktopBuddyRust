//! dialogue.rs — Egyptian Arabic + casual English dialogue library,
//! anti-repetition DialogueManager, and crisp premultiplied-alpha Win32
//! SpeechBubble with Arabic RTL / English LTR / mixed-language rendering.

use std::collections::{HashMap, VecDeque};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, CreatePen, CreateSolidBrush, DeleteDC,
    DeleteObject, DrawTextW, Polygon, RoundRect, SelectObject, SetBkMode, SetTextColor,
    AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    BLENDFUNCTION, DIB_RGB_COLORS, DT_CALCRECT, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_RTLREADING,
    DT_WORDBREAK, FW_MEDIUM, HDC, PS_NULL, PS_SOLID, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SetWindowPos, ShowWindow,
    UpdateLayeredWindow, CS_HREDRAW, CS_VREDRAW, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOSIZE,
    SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

pub fn pool_for(context: &str) -> &'static [&'static str] {
    match context {
        "programming" => &[
            "هو أنا بكتب كود ولا بفك شفرة؟",
            "إيه المشكلة المرة دي بقى؟",
            "It was working five minutes ago!",
            "استنى... أفهم أنا عملت إيه الأول.",
            "السطر ده شكله بريء، بس غالبًا هو السبب.",
            "هو القوس ده مقفول فين أصلًا؟",
            "ليه الكود بيشتغل لما أكون مش فاهم إزاي؟",
            "الكيبورد نفسه زهق مني خلاص.",
            "دقيقة تركيز... أو خمس دقايق نبص في السقف.",
            "Wait, why did that actually work?",
            "محتاج كوباية شاي قبل ما أكمل.",
            "المشكلة أكيد غلطة تافهة وهتبان بكرة.",
            "Just one more fix... famous last words.",
            "إحنا بنصلح باج ولا بنعمل باج جديد؟",
        ],
        "studying" => &[
            "طب ما نريح خمس دقايق... بقالنا ساعة بنقول كده.",
            "هو المنهج ده بيخلص أصلًا؟",
            "محمد صلاح مش هيسيبنا في حالنا.",
            "أنا محتاج إجازة من المذاكرة كلها.",
            "حسبي الله ونعم الوكيل.",
            "محمد الحقني!",
            "أنا بذاكر ولا بختبر صبري؟",
            "خلاص، مخي عمل Shutdown.",
            "الدرس ده طويل كده ليه؟",
            "أنا قريت الصفحة دي مرتين... ومفهمتش برضه.",
            "مش قادر أستوعب حاجة، بس مكملين.",
            "يا رب تخلص على خير.",
            "محتاج إجازة من الإجازة.",
            "أهم حاجة النية، والباقي على الله.",
        ],
        "gaming" => &[
            "لا لا، المرة دي كنت هكسب!",
            "دي كانت غلطة تكتيكية.",
            "إزاي الحركة دي عدّت عليا؟",
            "One more game!",
            "ثانية واحدة، أنا كنت مركز... تقريبًا.",
            "مستحيل، ده حظ مش أكتر!",
            "أهو ده اللي مكنتش عامل حسابه.",
            "ركز شوية، لسه نقدر نقلبها.",
            "Okay, that was actually clean.",
            "مفيش استسلام، جيم كمان وخلاص.",
            "إيدي اتلخبطت والله، مش أنا.",
            "المرة الجاية هتشوف اللعب بجد.",
        ],
        "watching" => &[
            "استنى استنى، إيه اللي حصل؟",
            "أنا مش مصدق اللي شوفته!",
            "هات فشار كمان.",
            "الحلقة الجاية بقى.",
            "لحظة... هم عملوا كده بجد؟",
            "Plot twist ولا أنا اللي سرحت؟",
            "ده أحسن وقت في اليوم بصراحة.",
            "الفشار قرب يخلص ودي أزمة كبيرة.",
            "Wait... rewind that part!",
            "مش هقوم غير لما الحلقة تخلص.",
            "حاسس إن في مصيبة جاية في المشهد الجاي.",
        ],
        "dancing" => &[
            "الأغنية دي مينفعش أقعد معاها.",
            "دي مينفعش تتساب من غير رقص!",
            "Okay, this is my song!",
            "سيبني أعيش اللحظة شوية.",
            "الإيقاع ده خطير بصراحة.",
            "محدش يكلمني دلوقتي، أنا في المود.",
            "المزاج عالي أوي النهاردة!",
            "Vibe check passed.",
        ],
        "crochet" => &[
            "غرزة كمان وخلاص... آخر واحدة والله.",
            "أنا دخلت في الموضوع ده بزيادة.",
            "استنى... أنا لخبطت ولا إيه؟",
            "محدش يلمس الخيط بتاعي.",
            "دي أهدى بكتير من البرمجة.",
            "الخيط راح فين؟ كان هنا حالًا.",
            "One stitch at a time.",
            "لو فكيت الصف ده هعيط.",
            "شكلها طالع حلو والله!",
        ],
        "reading" => &[
            "دقيقة واحدة، بقرأ.",
            "الفصل ده مش راضي يخلص.",
            "استنى، الحتة دي حلوة فعلًا.",
            "أنا نسيت كنت بقرأ في إيه أصلًا.",
            "محتاج كتاب يشرحلي الكتاب ده.",
            "التركيز في السماء... تقريبًا.",
            "صفحة كمان ونشوف آخرتها.",
        ],
        "spontaneous" => &[
            "استنى... سمعت حاجة؟",
            "حاسس إن حد بيبص عليا.",
            "أتمشى خطوتين كده وخلاص.",
            "ضهري وجعني من القعدة.",
            "رايح أشوف الدنيا هناك فيها إيه.",
            "أنا زهقت من المكان ده، هغيّر زاوية.",
            "بصراحة محتاج أتحرك شوية.",
        ],
        "sleeping" => &[
            "خمس دقايق بس...",
            "Do not disturb.",
            "مش متاح حاليًا.",
            "ششش...",
            "سبني أكمل النوم...",
        ],
        "picked_up" => &[
            "إيه ده! نزلني!",
            "رايح بيا فين؟",
            "Hey! Put me down!",
            "كنت قاعد في حالي والله!",
            "بالراحة طيب!",
            "هو أنا شنطة؟",
        ],
        "dropped" => &[
            "أوبّا!",
            "الحمد لله جت سليمة!",
            "That was dramatic.",
            "تمام، رجعت تاني.",
            "بالراحة مش كده!",
        ],
        "happy" => &[
            "يا سلام، الدنيا ماشية فل!",
            "أيوة بقى!",
            "Nice!",
            "المزاج رايق النهاردة.",
        ],
        "frustrated" => &[
            "يا صبر أيوب...",
            "ليه كده بس؟",
            "I need a break.",
            "مش ناقصة توتر خالص.",
        ],
        "surprised" => &[
            "إيه ده؟!",
            "ثانية واحدة... إيه اللي حصل؟",
            "Wait what?!",
            "استنى كده!",
        ],
        "curious" => &[
            "هممم... بتعمل إيه بالظبط؟",
            "استنى كده، ده شكله مثير للاهتمام.",
            "هو أنا متابع صح ولا فاتني حاجة؟",
            "تمام، مكملين ونشوف آخرتها.",
        ],
        "bored" => &[
            "أنا زهقت بصراحة.",
            "مفيش أي جديد؟",
            "Sooo bored...",
            "هنعمل إيه دلوقتي؟",
        ],
        "hit" => &[
            "إيه يا عم بالراحة شوية!",
            "أووتش! بتضربني ليه؟",
            "هو أنا عملت لك إيه؟",
            "Easy! أنا مش كيس ملاكمة.",
            "بطّل هزار تقيل بقى!",
            "استنى... دي جت بالغلط ولا قاصد؟",
        ],
        "annoyed" => &[
            "هو أنا عملتلك إيه بس؟",
            "خلاص بقى، سيبني في حالي!",
            "أنا بدأت أفقد أعصابي.",
            "مش هتعامل معاك دلوقتي.",
            "ماشي، هنشوف آخرتها.",
            "هو أنا لعبة في إيدك؟",
            "خلاص، أنا زعلت منك.",
            "Seriously? تاني؟",
        ],
        "revenge" => &[
            "اقفل البرنامج ده بقى!",
            "أنا ممكن أقفلك البرنامج ده وأمشي... بهزر، بس احذر!",
            "استنى عليا بس!",
            "أنت محتاج تتربى شوية!",
            "تخيل أدوس على الـ X دلوقتي... لأ مش هدوس، بس متستفزنيش!",
        ],
        "positive_pet" => &[
            "أيوة كده، ده الكلام!",
            "خلاص، سامحتك... المرة دي بس.",
            "Okay fine, أنت لسه صاحبي.",
            "المزاج اتعدل شوية والله.",
        ],
        "inactivity_short" => &[
            "رحت فين؟ سبتني لوحدي؟",
            "ألوو... في حد هنا؟",
            "أتمدد شوية عقبال ما ترجع.",
        ],
        "inactivity_extended" => &[
            "مش هنقوم بقى؟",
            "الكمبيوتر نفسه محتاج ينام.",
            "إيه رأيك نقفل اليوم؟ (بهزر، القرار قرارك!)",
            "طيب أنا داخل أنام... لما ترجع ابقى صحيني.",
        ],
        "edge_sit" => &[
            "ماسك في طرف النافذة بالعافية!",
            "لو سبت إيدي هقع، خلي بالك!",
            "إيدي بدأت تتعب بس المنظر جامد.",
            "متحركش النافذة بسرعة يا عم!",
        ],
        "fall_recover" => &[
            "إيه ده؟ أنا كنت فاكر نفسي ماسك كويس!",
            "وقعة محترمة بصراحة...",
            "محدش شاف حاجة، تمام؟",
            "إيدي اتزحلقت والله، مش أنا!",
            "الحمد لله جت في الأرض مش فيا!",
        ],
        _ => &[
            "أنا زهقت.",
            "حسبي الله ونعم الوكيل.",
            "هو إحنا هنفضل كده كتير؟",
            "أنا كنت بعمل إيه؟",
            "مش وقته خالص.",
            "Anyway...",
            "أنا عندي اعتراض.",
            "مفيش حاجة بتحصل؟",
            "أنا موجود هنا على فكرة.",
            "إحنا قاعدين كده ليه؟",
            "بفكر أنام... بس مكسل أتحرك.",
            "الجو هادي بزيادة، في حاجة غلط.",
            "عادي، متعود على التجاهل ده.",
            "I'm just here.",
        ],
    }
}

pub struct DialogueManager {
    recent: VecDeque<&'static str>,
    last_by_context: HashMap<&'static str, &'static str>,
    history_size: usize,
}

impl DialogueManager {
    pub fn new(history_size: usize) -> Self {
        Self {
            recent: VecDeque::with_capacity(history_size),
            last_by_context: HashMap::new(),
            history_size,
        }
    }

    pub fn pick_line(&mut self, context: &'static str, rand_u32: u32) -> &'static str {
        let pool = pool_for(context);
        let last_ctx = self.last_by_context.get(context).copied();
        let fresh: Vec<&'static str> = pool
            .iter()
            .copied()
            .filter(|line| !self.recent.contains(line) && Some(*line) != last_ctx)
            .collect();
        let chosen = if !fresh.is_empty() {
            fresh[(rand_u32 as usize) % fresh.len()]
        } else {
            let not_last: Vec<&'static str> = pool
                .iter()
                .copied()
                .filter(|line| Some(*line) != last_ctx)
                .collect();
            if !not_last.is_empty() {
                not_last[(rand_u32 as usize) % not_last.len()]
            } else {
                pool[(rand_u32 as usize) % pool.len()]
            }
        };
        if self.recent.len() >= self.history_size {
            self.recent.pop_front();
        }
        self.recent.push_back(chosen);
        self.last_by_context.insert(context, chosen);
        chosen
    }
}

/// Returns true if the text contains any Arabic Unicode characters.
pub fn contains_arabic(text: &str) -> bool {
    text.chars()
        .any(|ch| ('\u{0600}'..='\u{06FF}').contains(&ch) || ('\u{0750}'..='\u{077F}').contains(&ch))
}

/// Returns true when the text should be laid out RTL: any line with Arabic
/// majority or whose first strong directional letter is Arabic.
pub fn is_rtl_dominant(text: &str) -> bool {
    if !contains_arabic(text) {
        return false;
    }
    let mut arabic_count = 0usize;
    let mut latin_count = 0usize;
    let mut first_strong: Option<bool> = None;
    for ch in text.chars() {
        let is_ar = ('\u{0600}'..='\u{06FF}').contains(&ch) || ('\u{0750}'..='\u{077F}').contains(&ch);
        let is_lat = ch.is_ascii_alphabetic();
        if is_ar {
            arabic_count += 1;
            if first_strong.is_none() {
                first_strong = Some(true);
            }
        } else if is_lat {
            latin_count += 1;
            if first_strong.is_none() {
                first_strong = Some(false);
            }
        }
    }
    match first_strong {
        Some(true) => true,
        Some(false) => arabic_count >= latin_count,
        None => false,
    }
}

/// Prepare text for clean Win32 DrawTextW BiDi punctuation ordering.
fn prepare_bidi_text(text: &str, is_rtl: bool) -> String {
    if is_rtl {
        format!("\u{200F}{text}\u{200F}")
    } else {
        text.to_string()
    }
}

/// Readable bubble duration scaled to message length (3.4s – 6.8s).
pub fn recommended_duration_ms(text: &str) -> u64 {
    let chars = text.chars().count() as u64;
    (3400 + chars * 55).clamp(3400, 6800)
}

unsafe extern "system" fn bubble_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn ensure_bubble_class() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let hinstance = GetModuleHandleW(None).unwrap();
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(bubble_wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: w!("DesktopBuddySpeechBubble"),
            ..Default::default()
        };
        RegisterClassW(&wc);
    });
}

pub struct SpeechBubble {
    hwnd: HWND,
    width: i32,
    height: i32,
    tail_above: bool,
    visible: bool,
    pub hide_at_tick: u64,
}

impl Drop for SpeechBubble {
    fn drop(&mut self) {
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

impl SpeechBubble {
    pub fn new() -> Self {
        ensure_bubble_class();
        let hwnd = unsafe {
            let hinstance = GetModuleHandleW(None).unwrap();
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
                w!("DesktopBuddySpeechBubble"),
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                100,
                40,
                None,
                None,
                hinstance,
                None,
            )
            .unwrap_or_default()
        };
        Self {
            hwnd,
            width: 100,
            height: 40,
            tail_above: false,
            visible: false,
            hide_at_tick: 0,
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn hide(&mut self) {
        if self.visible && !self.hwnd.0.is_null() {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.visible = false;
        }
    }

    pub fn compute_pos(&self, anchor: RECT, screen: RECT) -> (i32, i32, bool) {
        let center_x = (anchor.left + anchor.right) / 2;
        let x = (center_x - self.width / 2)
            .clamp(screen.left + 8, (screen.right - self.width - 8).max(screen.left + 8));
        let y_above = anchor.top - self.height + 18;
        if y_above >= screen.top + 8 {
            (x, y_above, false)
        } else {
            let y_below = (anchor.bottom + 4).min((screen.bottom - self.height - 8).max(screen.top + 8));
            (x, y_below, true)
        }
    }

    pub fn reposition(&self, anchor: RECT, screen: RECT) {
        if !self.visible || self.hwnd.0.is_null() {
            return;
        }
        let (x, y, _) = self.compute_pos(anchor, screen);
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                x,
                y,
                self.width,
                self.height,
                SWP_NOACTIVATE | SWP_NOSIZE,
            );
        }
    }

    pub fn show_message(
        &mut self,
        text: &str,
        anchor: RECT,
        screen: RECT,
        current_tick: u64,
        duration_ms: u64,
    ) {
        if text.is_empty() || self.hwnd.0.is_null() {
            return;
        }
        let is_rtl = is_rtl_dominant(text);
        let prepared = prepare_bidi_text(text, is_rtl);
        let mut wide: Vec<u16> = prepared.encode_utf16().collect();
        let max_text_w = 248;
        let pad_x = 16;
        let pad_y = 10;
        let tail_h = 8;

        unsafe {
            let hfont = CreateFontW(
                -16,
                0,
                0,
                0,
                FW_MEDIUM.0 as i32,
                0,
                0,
                0,
                1,
                0,
                0,
                ANTIALIASED_QUALITY.0 as u32,
                0,
                w!("Segoe UI"),
            );

            let measure_dc = CreateCompatibleDC(HDC::default());
            let old_f = SelectObject(measure_dc, hfont);
            let mut calc_rc = RECT {
                left: 0,
                top: 0,
                right: max_text_w,
                bottom: 0,
            };
            let mut flags = DT_WORDBREAK | DT_NOPREFIX | DT_CALCRECT;
            flags |= if is_rtl { DT_RTLREADING | DT_RIGHT } else { DT_LEFT };
            DrawTextW(measure_dc, &mut wide, &mut calc_rc, flags);
            SelectObject(measure_dc, old_f);
            let _ = DeleteDC(measure_dc);

            let text_w = (calc_rc.right - calc_rc.left).max(48);
            let text_h = (calc_rc.bottom - calc_rc.top).max(18);
            let bw = (text_w + pad_x * 2 + 6).min(max_text_w + pad_x * 2 + 6);
            let bh = text_h + pad_y * 2 + tail_h;
            self.width = bw;
            self.height = bh;

            let (x, y, tail_above) = self.compute_pos(anchor, screen);
            self.tail_above = tail_above;

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: bw,
                    biHeight: -bh,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };

            let mut bits_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
            let Ok(hbitmap) = CreateDIBSection(HDC::default(), &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0)
            else {
                let _ = DeleteObject(hfont);
                return;
            };

            let total = (bw * bh * 4) as usize;
            let pixels = std::slice::from_raw_parts_mut(bits_ptr as *mut u8, total);
            pixels.fill(0);

            let mem_dc = CreateCompatibleDC(HDC::default());
            let old_bmp = SelectObject(mem_dc, hbitmap);
            let old_font = SelectObject(mem_dc, hfont);

            let box_top = if self.tail_above { tail_h + 1 } else { 1 };
            let box_bottom = if self.tail_above { bh - 1 } else { bh - tail_h - 1 };

            let bg_brush = CreateSolidBrush(COLORREF(0x00F5FDFF)); // cream RGB(255,253,245)
            let border_pen = CreatePen(PS_SOLID, 2, COLORREF(0x002E2323)); // dark slate border
            let null_pen = CreatePen(PS_NULL, 0, COLORREF(0));

            let old_brush = SelectObject(mem_dc, bg_brush);
            let old_pen = SelectObject(mem_dc, border_pen);
            let _ = RoundRect(mem_dc, 1, box_top, bw - 1, box_bottom, 16, 16);

            // Draw clean pointer tail pointing toward the character
            let mid_x = (bw / 2).clamp(16, (bw - 16).max(16));
            let tail_pts = if self.tail_above {
                [
                    POINT { x: mid_x - 7, y: box_top + 1 },
                    POINT { x: mid_x, y: 1 },
                    POINT { x: mid_x + 7, y: box_top + 1 },
                ]
            } else {
                [
                    POINT { x: mid_x - 7, y: box_bottom - 2 },
                    POINT { x: mid_x, y: bh - 1 },
                    POINT { x: mid_x + 7, y: box_bottom - 2 },
                ]
            };
            let _ = SelectObject(mem_dc, null_pen);
            let _ = Polygon(mem_dc, &tail_pts);
            let _ = SelectObject(mem_dc, border_pen);
            let _ = windows::Win32::Graphics::Gdi::MoveToEx(mem_dc, tail_pts[0].x, tail_pts[0].y, None);
            let _ = windows::Win32::Graphics::Gdi::LineTo(mem_dc, tail_pts[1].x, tail_pts[1].y);
            let _ = windows::Win32::Graphics::Gdi::LineTo(mem_dc, tail_pts[2].x, tail_pts[2].y);

            SelectObject(mem_dc, old_brush);
            SelectObject(mem_dc, old_pen);
            let _ = DeleteObject(bg_brush);
            let _ = DeleteObject(border_pen);
            let _ = DeleteObject(null_pen);

            let _ = SetBkMode(mem_dc, TRANSPARENT);
            SetTextColor(mem_dc, COLORREF(0x00221C1C));
            let mut draw_rc = RECT {
                left: pad_x,
                top: box_top + pad_y - 1,
                right: bw - pad_x,
                bottom: box_bottom - pad_y + 2,
            };
            let mut draw_flags = DT_WORDBREAK | DT_NOPREFIX;
            draw_flags |= if is_rtl { DT_RTLREADING | DT_RIGHT } else { DT_LEFT };
            DrawTextW(mem_dc, &mut wide, &mut draw_rc, draw_flags);

            // Convert painted RGB pixels to proper premultiplied BGRA (alpha = 248)
            let alpha: u32 = 248;
            for i in (0..total).step_by(4) {
                let b = pixels[i] as u32;
                let g = pixels[i + 1] as u32;
                let r = pixels[i + 2] as u32;
                if b != 0 || g != 0 || r != 0 {
                    pixels[i] = ((b * alpha) / 255) as u8;
                    pixels[i + 1] = ((g * alpha) / 255) as u8;
                    pixels[i + 2] = ((r * alpha) / 255) as u8;
                    pixels[i + 3] = alpha as u8;
                }
            }

            let dst_pt = POINT { x, y };
            let src_pt = POINT { x: 0, y: 0 };
            let size = SIZE { cx: bw, cy: bh };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                self.hwnd,
                HDC::default(),
                Some(&dst_pt),
                Some(&size),
                mem_dc,
                Some(&src_pt),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            self.visible = true;
            let dur = if duration_ms == 0 {
                recommended_duration_ms(text)
            } else {
                duration_ms
            };
            self.hide_at_tick = current_tick + (dur / 50).max(20);

            SelectObject(mem_dc, old_font);
            SelectObject(mem_dc, old_bmp);
            let _ = DeleteDC(mem_dc);
            let _ = DeleteObject(hbitmap);
            let _ = DeleteObject(hfont);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_direction_detection() {
        assert!(is_rtl_dominant("هو أنا بكتب كود ولا بفك شفرة؟"));
        assert!(is_rtl_dominant("Wait... أنا قريت الصفحة دي مرتين ومفهمتش برضه."));
        assert!(!is_rtl_dominant("It was working five minutes ago!"));
        assert!(!is_rtl_dominant("Just one more fix... famous last words."));
    }

    #[test]
    fn test_recommended_duration() {
        assert_eq!(recommended_duration_ms("أوبّا!"), 3730);
        assert!(recommended_duration_ms("طب ما نريح خمس دقايق... بقالنا ساعة بنقول كده.") > 5500);
        assert_eq!(recommended_duration_ms(&"a".repeat(200)), 6800);
    }

    #[test]
    fn test_anti_repetition() {
        let mut dm = DialogueManager::new(20);
        let mut prev = "";
        for i in 0..10u32 {
            let line = dm.pick_line("sleeping", i);
            assert_ne!(line, prev);
            prev = line;
        }
    }
}
