//! The prebuilt Skia library was compiled against a newer MSVC STL than an older toolset (14.35)
//! ships, which lacks these vectorised helpers. build.rs points the linker's /ALTERNATENAME at these
//! functions, so they are used only when the real symbol is unresolved and can never collide with it.
//! Same contract as the STL's (first smallest, first largest, and for minmax the last largest),
//! over floats without NaNs.
#![allow(non_snake_case)]

#[repr(C)]
pub struct MinMax {
    min: *const f32,
    max: *const f32,
}

unsafe fn scan(
    first: *const f32,
    last: *const f32,
    want_max: bool,
    last_wins_ties: bool,
) -> *const f32 {
    let mut best = first;
    let mut p = first;
    while p != last {
        let (v, b) = (*p, *best);
        let better = if want_max {
            v > b || (last_wins_ties && v == b)
        } else {
            v < b
        };
        if better {
            best = p;
        }
        p = p.add(1);
    }
    best
}

#[no_mangle]
pub unsafe extern "C" fn claude_sessions_fallback_std_min_element_f(
    first: *const f32,
    last: *const f32,
) -> *const f32 {
    scan(first, last, false, false)
}

#[no_mangle]
pub unsafe extern "C" fn claude_sessions_fallback_std_max_element_f(
    first: *const f32,
    last: *const f32,
) -> *const f32 {
    scan(first, last, true, false)
}

#[no_mangle]
pub unsafe extern "C" fn claude_sessions_fallback_std_minmax_element_f(
    first: *const f32,
    last: *const f32,
) -> MinMax {
    MinMax {
        min: scan(first, last, false, false),
        max: scan(first, last, true, true),
    }
}

#[no_mangle]
pub unsafe extern "C" fn claude_sessions_fallback_std_search_1(
    first1: *const u8,
    last1: *const u8,
    first2: *const u8,
    last2: *const u8,
) -> *const u8 {
    let (hay, needle) = (
        std::slice::from_raw_parts(first1, last1.offset_from(first1) as usize),
        std::slice::from_raw_parts(first2, last2.offset_from(first2) as usize),
    );
    if needle.is_empty() {
        return first1;
    }
    match hay.windows(needle.len()).position(|w| w == needle) {
        Some(i) => first1.add(i),
        None => last1,
    }
}

#[no_mangle]
pub unsafe extern "C" fn claude_sessions_fallback_std_find_last_trivial_1(
    first: *const u8,
    last: *const u8,
    val: u8,
) -> *const u8 {
    let hay = std::slice::from_raw_parts(first, last.offset_from(first) as usize);
    match hay.iter().rposition(|b| *b == val) {
        Some(i) => first.add(i),
        None => last,
    }
}

#[no_mangle]
pub unsafe extern "C" fn claude_sessions_fallback_std_find_first_of_trivial_pos_1(
    first1: *const u8,
    size1: usize,
    first2: *const u8,
    size2: usize,
) -> usize {
    let (hay, set) = (
        std::slice::from_raw_parts(first1, size1),
        std::slice::from_raw_parts(first2, size2),
    );
    hay.iter().position(|b| set.contains(b)).unwrap_or(size1)
}
