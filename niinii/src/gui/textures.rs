use std::{
    collections::HashMap,
    sync::{Arc, Weak},
};

use dear_imgui_rs::{Context, ManagedTextureId, OwnedTextureData, TextureFormat};

use super::Error;

/// Decoded pixels, 8-bit RGBA with straight alpha.
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl std::fmt::Debug for Rgba {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Rgba({}x{})", self.width, self.height)
    }
}

/// A texture for each image the UI draws, kept while its pixels are.
#[derive(Default)]
pub(super) struct Textures {
    /// Keyed by the pixels' address, which the `Weak` keeps from being reused.
    live: HashMap<usize, (Weak<Rgba>, ManagedTextureId)>,
    wanted: Vec<Arc<Rgba>>,
}

impl Textures {
    /// The texture of `image`, or `None` until the frame after it is first
    /// asked for: textures are registered between frames.
    pub(super) fn get(&mut self, image: &Arc<Rgba>) -> Option<ManagedTextureId> {
        let key = Arc::as_ptr(image) as usize;
        if let Some((_, id)) = self.live.get(&key) {
            return Some(*id);
        }
        if !self.wanted.iter().any(|w| Arc::ptr_eq(w, image)) {
            self.wanted.push(Arc::clone(image));
        }
        None
    }

    /// Registers the textures asked for and removes those whose pixels are
    /// gone. Between frames.
    pub(super) fn sync(&mut self, imgui: &mut Context) -> Result<(), Error> {
        let gone: Vec<usize> = self
            .live
            .iter()
            .filter(|(_, (pixels, _))| pixels.strong_count() == 0)
            .map(|(key, _)| *key)
            .collect();
        for key in gone {
            if let Some((_, id)) = self.live.remove(&key) {
                imgui.remove_texture(id)?;
            }
        }
        for image in self.wanted.drain(..) {
            let texture = OwnedTextureData::from_pixels(
                TextureFormat::RGBA32,
                image.width,
                image.height,
                &image.pixels,
            )?;
            let id = imgui.register_texture(texture);
            self.live
                .insert(Arc::as_ptr(&image) as usize, (Arc::downgrade(&image), id));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_while_its_pixels_are() {
        let _lock = super::super::test_context_lock();
        let mut imgui = Context::create();
        let mut textures = Textures::default();
        let image = Arc::new(Rgba {
            width: 2,
            height: 1,
            pixels: vec![255; 8],
        });
        assert!(textures.get(&image).is_none(), "before the frame ends");
        textures.sync(&mut imgui).expect("sync");
        let id = textures.get(&image).expect("registered");
        assert_eq!(imgui.with_texture(id, |t| t.width()).ok(), Some(2));

        drop(image);
        textures.sync(&mut imgui).expect("sync");
        assert!(textures.live.is_empty());
        assert!(imgui.with_texture(id, |_| ()).is_err(), "still registered");
    }
}
