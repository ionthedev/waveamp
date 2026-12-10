use std::fs::File;
use std::path::Path;

use egui::{ColorImage, Context, TextureHandle, TextureOptions};
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::{MetadataOptions, MetadataRevision, StandardTagKey, StandardVisualKey};
use symphonia::core::probe::Hint;

pub const MUSIC_TYPES: &[&str] = &["mp3", "wav", "flac", "ogg", "oga", "m4a", "aac", "mp4"];

#[derive(Default)]
pub struct Tags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub artwork: Option<Vec<u8>>,
}

impl Tags {
    fn read_revision(&mut self, revision: &MetadataRevision, with_artwork: bool) {
        for tag in revision.tags() {
            let field = match tag.std_key {
                Some(StandardTagKey::TrackTitle) => &mut self.title,
                Some(StandardTagKey::Artist) => &mut self.artist,
                Some(StandardTagKey::Album) => &mut self.album,
                _ => continue,
            };
            let value = tag.value.to_string();
            if !value.trim().is_empty() {
                field.get_or_insert(value);
            }
        }
        if with_artwork && self.artwork.is_none() {
            let visuals = revision.visuals();
            self.artwork = visuals
                .iter()
                .find(|visual| visual.usage == Some(StandardVisualKey::FrontCover))
                .or_else(|| visuals.first())
                .map(|visual| visual.data.to_vec());
        }
    }
}

pub fn read_tags(path: &Path, with_artwork: bool) -> Tags {
    let mut tags = Tags::default();
    let Ok(file) = File::open(path) else {
        return tags;
    };
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|value| value.to_str()) {
        hint.with_extension(extension);
    }
    let options = MetadataOptions {
        limit_metadata_bytes: symphonia::core::meta::Limit::Maximum(8 * 1024 * 1024),
        limit_visual_bytes: symphonia::core::meta::Limit::Maximum(8 * 1024 * 1024),
    };
    if let Ok(mut probed) =
        symphonia::default::get_probe().format(&hint, stream, &FormatOptions::default(), &options)
    {
        if let Some(revision) = probed.format.metadata().current() {
            tags.read_revision(revision, with_artwork);
        }
        if let Some(metadata) = probed.metadata.get() {
            if let Some(revision) = metadata.current() {
                tags.read_revision(revision, with_artwork);
            }
        }
    }
    tags
}

pub fn cover_texture(ctx: &Context, path: &Path) -> Option<TextureHandle> {
    let tags = read_tags(path, true);
    let cover = tags.artwork?;
    let mut reader = image::ImageReader::new(std::io::Cursor::new(cover))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(32 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().ok()?.thumbnail(512, 512).to_rgba8();
    let dimensions = [image.width() as usize, image.height() as usize];
    let pixels = ColorImage::from_rgba_unmultiplied(dimensions, image.as_raw());
    Some(ctx.load_texture("album cover", pixels, TextureOptions::LINEAR))
}
