//! The files of FastHub: settings, pinned texts, and pictures the user saves.
use std::{
    io,
    path::{Path, PathBuf},
};

use fast_protocol::Program;
use fasthub_core::{image::Image, settings::Settings};
use fasthub_win::{pins::set_aside, system::write_whole};
use windows::{
    core::{w, Interface, Result, GUID, HSTRING},
    Win32::{
        Foundation::{E_FAIL, HGLOBAL, HWND},
        Graphics::Imaging::{
            CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat24bppBGR, IWICImagingFactory,
            WICBitmapEncoderNoCache,
        },
        System::Com::{
            CoCreateInstance, CoTaskMemFree, StructuredStorage::CreateStreamOnHGlobal, CLSCTX_INPROC_SERVER,
            STREAM_SEEK_END, STREAM_SEEK_SET,
        },
        UI::Shell::{
            Common::COMDLG_FILTERSPEC, FOLDERID_LocalAppData, FileOpenDialog, FileSaveDialog, IFileDialog,
            IFileOpenDialog, IFileSaveDialog, SHGetKnownFolderPath, FOS_DONTADDTORECENT, FOS_FORCEFILESYSTEM,
            FOS_NOCHANGEDIR, KF_FLAG_DEFAULT, SIGDN_FILESYSPATH,
        },
    },
};

use crate::store::{self, Loaded};

/// `%LOCALAPPDATA%\FastHub`, asked of Windows and not of the environment.
pub fn folder() -> Option<PathBuf> {
    Some(known_folder(&FOLDERID_LocalAppData)?.join(Program::FastHub.name()))
}

/// Where Windows says one of its folders is.
pub fn known_folder(id: &GUID) -> Option<PathBuf> {
    // SAFETY: the text ends with zero and is freed once it was copied.
    unsafe {
        let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let text = path.to_string().ok();
        CoTaskMemFree(Some(path.0.cast()));
        Some(PathBuf::from(text?))
    }
}

/// Reads the settings. A damaged file is kept under another name.
pub fn read_settings(folder: &Path) -> Loaded {
    let loaded = store::read_settings(folder, set_aside, write_whole);
    for error in &loaded.problems {
        fast_log::error("ReadSettings", error);
    }
    loaded
}

pub fn save_settings(folder: &Path, settings: &Settings) -> io::Result<()> {
    write_whole(&folder.join("settings.json"), settings.to_text().as_bytes())
}

/// Lets the user show a program file. None when they changed their mind.
pub fn choose_program(owner: HWND, name: &str) -> Option<String> {
    let filter = [COMDLG_FILTERSPEC { pszName: w!("程式"), pszSpec: w!("*.exe") }];
    let title = HSTRING::from(format!("{name} 在哪裡？"));
    // SAFETY: the texts live through the calls.
    unsafe {
        let dialog: IFileOpenDialog = create(&FileOpenDialog).ok()?;
        dialog.SetFileTypes(&filter).ok()?;
        dialog.SetTitle(&title).ok()?;
        ask(&dialog.cast().ok()?, owner)
    }
}

/// Lets the user choose where a picture goes, and writes it there as PNG. None when they changed their mind.
pub fn save_picture(owner: HWND, image: &Image, name: &str) -> Option<Result<()>> {
    let filter = [COMDLG_FILTERSPEC { pszName: w!("PNG 圖片"), pszSpec: w!("*.png") }];
    // SAFETY: the texts live through the calls.
    let file = unsafe {
        let dialog: IFileSaveDialog = create(&FileSaveDialog).ok()?;
        dialog.SetFileTypes(&filter).ok()?;
        dialog.SetDefaultExtension(w!("png")).ok()?;
        dialog.SetFileName(&HSTRING::from(name)).ok()?;
        ask(&dialog.cast().ok()?, owner)?
    };
    Some(write_png(image, &file))
}

fn create<T: Interface>(class: &GUID) -> Result<T> {
    // SAFETY: a plain COM call; this thread has started COM.
    unsafe { CoCreateInstance(class, None, CLSCTX_INPROC_SERVER) }
}

fn ask(dialog: &IFileDialog, owner: HWND) -> Option<String> {
    // SAFETY: the text ends with zero and is freed once it was copied.
    unsafe {
        dialog
            .SetOptions(dialog.GetOptions().ok()? | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR | FOS_DONTADDTORECENT)
            .ok()?;
        dialog.Show(Some(owner)).ok()?;
        let path = dialog.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let text = path.to_string().ok();
        CoTaskMemFree(Some(path.0.cast()));
        text
    }
}

/// The file is only replaced once the whole picture is there.
fn write_png(image: &Image, file: &str) -> Result<()> {
    store::replace_file(Path::new(file), &png(image)?)?;
    Ok(())
}

fn png(image: &Image) -> Result<Vec<u8>> {
    let (width, height, stride) = (image.width() as u32, image.height() as u32, image.width() as u32 * 3);
    // SAFETY: every value outlives its call, the pixels are as many as the size says, and the bytes read fit into the
    // buffer whose length is passed.
    unsafe {
        let wic: IWICImagingFactory = create(&CLSID_WICImagingFactory)?;
        // In memory that goes with the stream.
        let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
        let encoder = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let (mut frame, mut options) = (None, None);
        encoder.CreateNewFrame(&mut frame, &mut options)?;
        let frame = frame.ok_or(E_FAIL)?;
        frame.Initialize(options.as_ref())?;
        frame.SetSize(width, height)?;
        let mut format = GUID_WICPixelFormat24bppBGR;
        frame.SetPixelFormat(&mut format)?;
        // Windows says here what it takes instead. This one is always taken.
        if format != GUID_WICPixelFormat24bppBGR {
            return Err(E_FAIL.into());
        }
        frame.WritePixels(height, stride, image.pixels())?;
        frame.Commit()?;
        encoder.Commit()?;
        let mut size = 0;
        stream.Seek(0, STREAM_SEEK_END, Some(&mut size))?;
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let mut bytes = vec![0; u32::try_from(size).map_err(|_| E_FAIL)? as usize];
        let mut read = 0;
        stream.Read(bytes.as_mut_ptr().cast(), bytes.len() as u32, Some(&mut read)).ok()?;
        if read as usize != bytes.len() {
            return Err(E_FAIL.into());
        }
        Ok(bytes)
    }
}
