//! Whether the system wants movement on screen.

/// True when animations are switched off in Windows. False on other systems and
/// when Windows cannot tell. Asked when a movement starts, so a change of the
/// setting works without a restart.
pub fn reduced() -> bool {
    #[cfg(windows)]
    {
        windows_animations_off()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// `movement`, or `None` when it must not play.
pub fn starts<T>(movement: T, reduced: bool) -> Option<T> {
    (!reduced).then_some(movement)
}

#[cfg(windows)]
fn windows_animations_off() -> bool {
    const SPI_GETCLIENTAREAANIMATION: u32 = 0x1042;

    #[link(name = "user32")]
    extern "system" {
        fn SystemParametersInfoW(
            action: u32,
            param: u32,
            value: *mut core::ffi::c_void,
            update: u32,
        ) -> i32;
    }

    // A Windows BOOL.
    let mut animations: i32 = 1;
    // SAFETY: for this action `value` must point to a BOOL, which `animations` is
    // for the whole call. The call only reads a setting.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut animations as *mut i32).cast(),
            0,
        )
    };
    ok != 0 && animations == 0
}
