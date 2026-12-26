//! Checks that movies importing one library share its bytes and nothing else,
//! on small movies made here.

use std::sync::Arc;

use ruffle_core::backend::navigator::{NullExecutor, NullNavigatorBackend};
use ruffle_core::string::AvmString;
use ruffle_core::tag_utils::SwfMovieData;
use ruffle_core::{PlayerBuilder, swf};

fn write(tags: &[swf::Tag]) -> Vec<u8> {
    let mut out = Vec::new();
    swf::write_swf(&swf::Header::default_with_swf_version(8), tags, &mut out)
        .expect("the movie is written");
    out
}

/// A library with one exported clip of three frames, `icon`.
fn library() -> Vec<u8> {
    use swf::*;
    write(&[
        Tag::DefineSprite(Sprite {
            id: 1,
            num_frames: 3,
            tags: vec![Tag::ShowFrame, Tag::ShowFrame, Tag::ShowFrame],
        }),
        Tag::ExportAssets(vec![ExportedAsset {
            id: 1,
            name: "icon".into(),
        }]),
        Tag::ShowFrame,
    ])
}

/// A movie that imports `icon` from each of `files`.
fn importer(files: &[&'static str]) -> Vec<u8> {
    use swf::*;
    let mut tags: Vec<_> = files
        .iter()
        .zip(1..)
        .map(|(file, id)| Tag::ImportAssets2 {
            url: (*file).into(),
            imports: vec![ExportedAsset {
                id,
                name: "icon".into(),
            }],
        })
        .collect();
    tags.push(Tag::ShowFrame);
    write(&tags)
}

#[test]
fn imports_of_one_file_share_its_bytes_but_not_its_movie() {
    let shared = Arc::new(library());
    let provider = move |path: &std::path::Path| {
        let name = path.file_name()?.to_str()?;
        Some(match name {
            "one.swf" => Arc::new(importer(&["icons.swf"])),
            "two.swf" => Arc::new(importer(&["iCons.swf"])),
            _ if name.eq_ignore_ascii_case("icons.swf") => shared.clone(),
            _ => return None,
        })
    };
    let executor = NullExecutor::new();
    let navigator = NullNavigatorBackend::with_base_path(&std::env::temp_dir(), &executor)
        .expect("navigator")
        .with_local_files(Arc::new(provider));
    let root = importer(&["one.swf", "two.swf", "icons.swf"]);
    let root = SwfMovieData::from_data(&root, "file:///root.swf".into(), None, None).unwrap();
    let player = PlayerBuilder::new()
        .with_navigator(navigator)
        .with_movie(root)
        .build();
    let mut player = player.lock().unwrap();
    player.preload(&mut ruffle_core::limits::ExecutionLimit::none());

    player.mutate_with_update_context(|ctx| {
        let stats = ctx.library.import_cache().stats();
        assert_eq!(stats.imports, 5, "one, two and the library three times");
        assert_eq!(stats.reused, 2);

        let named = |name: &str| -> Vec<_> {
            ctx.library
                .known_movies()
                .filter(|m| m.url().to_ascii_lowercase().ends_with(name))
                .collect()
        };
        let icons = named("icons.swf");
        assert_eq!(icons.len(), 3, "each import keeps a movie of its own");
        assert!(
            icons
                .iter()
                .all(|m| m.data().as_ptr() == icons[0].data().as_ptr())
        );

        // Each importer still finds the whole clip through its own import.
        let icon = AvmString::new_utf8(ctx.gc(), "icon");
        for origin in icons
            .iter()
            .chain(&named("one.swf"))
            .chain(&named("two.swf"))
        {
            let found = if origin.url().to_ascii_lowercase().ends_with("icons.swf") {
                ctx.library
                    .library_for_movie(*origin)
                    .and_then(|l| l.instantiate_by_export_name(&icon, ctx.gc()))
            } else {
                ctx.library
                    .instantiate_by_export_name_in_imports(*origin, &icon, ctx.gc())
            };
            let clip = found.and_then(|c| c.as_movie_clip()).expect("the clip");
            assert_eq!(clip.header_frames(), 3, "{}", origin.url());
        }
    });
}
