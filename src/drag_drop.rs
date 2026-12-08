#[cfg(windows)]
mod imp {
    use std::ffi::OsStr;
    use std::mem::{size_of, ManuallyDrop};
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr::{copy_nonoverlapping, null_mut};

    use windows::core::{implement, HRESULT, PCWSTR};
    use windows::Win32::Foundation::{
        BOOL, DATA_S_SAMEFORMATETC, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP,
        DRAGDROP_S_USEDEFAULTCURSORS, DV_E_FORMATETC, E_NOTIMPL, E_OUTOFMEMORY, HWND, LPARAM,
        OLE_E_ADVISENOTSUPPORTED, S_OK,
    };
    use windows::Win32::System::Com::{
        IAdviseSink, IDataObject, IDataObject_Impl, IEnumFORMATETC, IEnumSTATDATA, DVASPECT_CONTENT,
        FORMATETC, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT};

    const CF_UNICODETEXT_FORMAT: u16 = 13;
    const CF_HDROP_FORMAT: u16 = 15;
    use windows::Win32::System::Ole::{
        DoDragDrop, IDropSource, IDropSource_Impl, OleInitialize, OleUninitialize, DROPEFFECT,
        DROPEFFECT_COPY, DROPEFFECT_LINK,
    };
    use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
    use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{
        ILFree, IShellFolder, SHBindToParent, SHCreateStdEnumFmtEtc, SHParseDisplayName, DROPFILES,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow,
        SW_RESTORE,
    };

    #[implement(IDropSource)]
    struct DropSource;

    impl IDropSource_Impl for DropSource_Impl {
        fn QueryContinueDrag(
            &self,
            fescapepressed: BOOL,
            grfkeystate: MODIFIERKEYS_FLAGS,
        ) -> HRESULT {
            if fescapepressed.as_bool() {
                DRAGDROP_S_CANCEL
            } else if (grfkeystate.0 & MK_LBUTTON.0) == 0 {
                DRAGDROP_S_DROP
            } else {
                S_OK
            }
        }

        fn GiveFeedback(&self, _dweffect: DROPEFFECT) -> HRESULT {
            DRAGDROP_S_USEDEFAULTCURSORS
        }
    }

    #[implement(IDataObject)]
    struct FileDataObject {
        wide_path_z: Vec<u16>,
    }

    impl FileDataObject {
        fn new(path: &Path) -> Self {
            let mut wide: Vec<u16> = OsStr::new(path).encode_wide().collect();
            // Double null-terminated list for CF_HDROP
            wide.push(0);
            wide.push(0);
            Self { wide_path_z: wide }
        }

        fn hdrop_format() -> FORMATETC {
            FORMATETC {
                cfFormat: CF_HDROP_FORMAT,
                ptd: null_mut(),
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
            }
        }
        fn unicode_text_format() -> FORMATETC {
            FORMATETC {
                cfFormat: CF_UNICODETEXT_FORMAT,
                ptd: null_mut(),
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
            }
        }
    }

    impl IDataObject_Impl for FileDataObject_Impl {
        fn GetData(&self, pformatetcin: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
            unsafe {
                if pformatetcin.is_null() {
                    return Err(DV_E_FORMATETC.into());
                }
                let fmt = &*pformatetcin;
                if (fmt.tymed & (TYMED_HGLOBAL.0 as u32)) == 0 {
                    return Err(DV_E_FORMATETC.into());
                }

                if fmt.cfFormat == CF_UNICODETEXT_FORMAT {
                    // Single null-terminated UTF-16 path string
                    let text_len = self.wide_path_z.len().saturating_sub(1);
                    let total_bytes = text_len * size_of::<u16>();
                    let hglobal = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, total_bytes)
                        .map_err(|_| windows::core::Error::from(E_OUTOFMEMORY))?;
                    let ptr = GlobalLock(hglobal);
                    if ptr.is_null() {
                        return Err(E_OUTOFMEMORY.into());
                    }
                    copy_nonoverlapping(self.wide_path_z.as_ptr(), ptr as *mut u16, text_len);
                    let _ = GlobalUnlock(hglobal);
                    return Ok(STGMEDIUM {
                        tymed: TYMED_HGLOBAL.0 as u32,
                        u: STGMEDIUM_0 { hGlobal: hglobal },
                        pUnkForRelease: ManuallyDrop::new(None),
                    });
                }

                if fmt.cfFormat != CF_HDROP_FORMAT {
                    return Err(DV_E_FORMATETC.into());
                }

                let header_size = size_of::<DROPFILES>();
                let data_bytes = self.wide_path_z.len() * size_of::<u16>();
                let total_bytes = header_size + data_bytes;

                let hglobal = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, total_bytes)
                    .map_err(|_| windows::core::Error::from(E_OUTOFMEMORY))?;

                let ptr = GlobalLock(hglobal);
                if ptr.is_null() {
                    return Err(E_OUTOFMEMORY.into());
                }

                let dropfiles = ptr as *mut DROPFILES;
                (*dropfiles).pFiles = header_size as u32;
                (*dropfiles).fWide = BOOL(1);

                let dst = (ptr as *mut u8).add(header_size) as *mut u16;
                copy_nonoverlapping(self.wide_path_z.as_ptr(), dst, self.wide_path_z.len());

                let _ = GlobalUnlock(hglobal);

                Ok(STGMEDIUM {
                    tymed: TYMED_HGLOBAL.0 as u32,
                    u: STGMEDIUM_0 { hGlobal: hglobal },
                    pUnkForRelease: ManuallyDrop::new(None),
                })
            }
        }

        fn GetDataHere(
            &self,
            _pformatetc: *const FORMATETC,
            _pmedium: *mut STGMEDIUM,
        ) -> windows::core::Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn QueryGetData(&self, pformatetc: *const FORMATETC) -> HRESULT {
            unsafe {
                if pformatetc.is_null() {
                    return DV_E_FORMATETC;
                }
                let fmt = &*pformatetc;
                if (fmt.cfFormat == CF_HDROP_FORMAT || fmt.cfFormat == CF_UNICODETEXT_FORMAT)
                    && (fmt.tymed & (TYMED_HGLOBAL.0 as u32)) != 0
                {
                    S_OK
                } else {
                    DV_E_FORMATETC
                }
            }
        }

        fn GetCanonicalFormatEtc(
            &self,
            _pformatectin: *const FORMATETC,
            pformatetcout: *mut FORMATETC,
        ) -> HRESULT {
            unsafe {
                if !pformatetcout.is_null() {
                    (*pformatetcout).ptd = null_mut();
                }
            }
            DATA_S_SAMEFORMATETC
        }

        fn SetData(
            &self,
            _pformatetc: *const FORMATETC,
            _pmedium: *const STGMEDIUM,
            _frelease: BOOL,
        ) -> windows::core::Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn EnumFormatEtc(&self, _dwdirection: u32) -> windows::core::Result<IEnumFORMATETC> {
            let formats = [
                FileDataObject::hdrop_format(),
                FileDataObject::unicode_text_format(),
            ];
            unsafe { SHCreateStdEnumFmtEtc(&formats) }
        }

        fn DAdvise(
            &self,
            _pformatetc: *const FORMATETC,
            _advf: u32,
            _padvsink: Option<&IAdviseSink>,
        ) -> windows::core::Result<u32> {
            Err(OLE_E_ADVISENOTSUPPORTED.into())
        }

        fn DUnadvise(&self, _dwconnection: u32) -> windows::core::Result<()> {
            Err(OLE_E_ADVISENOTSUPPORTED.into())
        }

        fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
            Err(OLE_E_ADVISENOTSUPPORTED.into())
        }
    }

    pub(crate) fn create_shell_data_object(path: &Path) -> Option<IDataObject> {
        let mut wide: Vec<u16> = OsStr::new(path).encode_wide().collect();
        wide.push(0);
        unsafe {
            let mut pidl: *mut ITEMIDLIST = null_mut();
            if SHParseDisplayName(PCWSTR(wide.as_ptr()), None, &mut pidl, 0, None).is_err()
                || pidl.is_null()
            {
                return None;
            }
            let mut child_pidl: *mut ITEMIDLIST = null_mut();
            let folder: windows::core::Result<IShellFolder> =
                SHBindToParent(pidl, Some(&mut child_pidl));
            let res = match folder {
                Ok(parent) if !child_pidl.is_null() => {
                    let apidl = [child_pidl as *const ITEMIDLIST];
                    parent
                        .GetUIObjectOf::<_, IDataObject>(HWND::default(), &apidl, None)
                        .ok()
                }
                _ => None,
            };
            ILFree(Some(pidl));
            res
        }
    }

    unsafe extern "system" fn enum_resolve_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut buf = [0u16; 256];
        let len = GetWindowTextW(hwnd, &mut buf);
        if len > 0 {
            let title = String::from_utf16_lossy(&buf[..len as usize]);
            if title.contains("DaVinci Resolve") {
                let target = lparam.0 as *mut HWND;
                *target = hwnd;
                return BOOL(0);
            }
        }
        BOOL(1)
    }

    fn focus_davinci_resolve() {
        unsafe {
            let mut found = HWND::default();
            let _ = EnumWindows(
                Some(enum_resolve_window),
                LPARAM((&mut found as *mut HWND) as isize),
            );
            if !found.0.is_null() {
                if IsIconic(found).as_bool() {
                    let _ = ShowWindow(found, SW_RESTORE);
                }
                let _ = SetForegroundWindow(found);
            }
        }
    }

    pub fn start_file_drag(path: &Path, auto_switch_resolve: bool) -> Result<(), String> {
        if !path.exists() {
            return Err("File does not exist".to_string());
        }
        unsafe {
            let _ = ReleaseCapture();
            if auto_switch_resolve {
                focus_davinci_resolve();
            }
            let ole_hr = OleInitialize(None);
            let data_obj: IDataObject = create_shell_data_object(path)
                .unwrap_or_else(|| FileDataObject::new(path).into());
            let drop_src: IDropSource = DropSource.into();
            let mut effect = DROPEFFECT(0);
            let hr = DoDragDrop(
                &data_obj,
                &drop_src,
                DROPEFFECT_COPY | DROPEFFECT_LINK,
                &mut effect,
            );
            if ole_hr.is_ok() {
                OleUninitialize();
            }
            if hr == DRAGDROP_S_DROP || hr == DRAGDROP_S_CANCEL {
                Ok(())
            } else {
                Err(format!("Drag-and-drop failed (HRESULT 0x{:08X})", hr.0 as u32))
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::Path;
    pub fn start_file_drag(_path: &Path, _auto_switch_resolve: bool) -> Result<(), String> {
        Ok(())
    }
}

pub use imp::start_file_drag;

#[cfg(test)]
mod tests {
    #[test]
    fn check_ole_and_data_object() {
        let _player = crate::audio::player::AudioPlayer::new();
        unsafe {
            let hr = windows::Win32::System::Ole::OleInitialize(None);
            println!("OleInitialize AFTER AudioPlayer::new(): {:?}", hr);
            let obj = super::imp::create_shell_data_object(std::path::Path::new(
                r"C:\Windows\System32\notepad.exe",
            ));
            println!("Shell IDataObject created: {}", obj.is_some());
            assert!(obj.is_some());
            if hr.is_ok() {
                windows::Win32::System::Ole::OleUninitialize();
            }
        }
    }
}
