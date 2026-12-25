use super::*;

#[test]
fn a_theme_keeps_the_best_picture_for_a_name() {
    let dir = tempfile::tempdir().unwrap();
    let theme = dir.path().join("Theme");
    for sub in [
        "16x16/apps",
        "128x128/apps",
        "512x512/apps",
        "scalable/apps",
    ] {
        std::fs::create_dir_all(theme.join(sub)).unwrap();
    }
    let small = theme.join("16x16/apps/folder.png");
    let near = theme.join("128x128/apps/folder.png");
    let large = theme.join("512x512/apps/folder.png");
    for path in [&small, &near, &large] {
        std::fs::write(path, b"").unwrap();
    }

    let theme = Theme::at(theme);
    assert_eq!(theme.find("folder"), Some(near), "128 wins over 16 and 512");

    let vector = dir.path().join("Theme/scalable/apps/folder.svg");
    std::fs::write(&vector, b"").unwrap();
    let theme = Theme::at(dir.path().join("Theme"));
    assert_eq!(
        theme.find("folder"),
        Some(vector),
        "a vector draws at any size, so it beats the raster"
    );
}

#[test]
fn a_listed_theme_keeps_the_best_picture_for_a_name() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Theme");
    for sub in ["16x16/apps", "128x128/apps", "scalable/apps"] {
        std::fs::create_dir_all(root.join(sub)).unwrap();
    }
    let small = root.join("16x16/apps/folder.png");
    let near = root.join("128x128/apps/folder.png");
    for path in [&small, &near] {
        std::fs::write(path, b"").unwrap();
    }
    std::fs::write(
        root.join("index.theme"),
        "[Icon Theme]\nDirectories=16x16/apps,128x128/apps,scalable/apps\n",
    )
    .unwrap();

    let theme = Theme::at(root.clone());
    assert_eq!(
        theme.find("folder"),
        Some(near),
        "128 wins over 16, list order aside"
    );

    let vector = root.join("scalable/apps/folder.svg");
    std::fs::write(&vector, b"").unwrap();
    let theme = Theme::at(root);
    assert_eq!(
        theme.find("folder"),
        Some(vector),
        "a vector beats the rasters, list order aside"
    );
}

#[test]
fn listed_folders_match_the_full_index_for_carried_and_fallback_names() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Theme");
    for sub in [
        "16x16/apps",
        "128x128/apps",
        "512x512/apps",
        "scalable/apps",
        "unlisted/apps",
    ] {
        std::fs::create_dir_all(root.join(sub)).unwrap();
    }
    for path in [
        "16x16/apps/folder.png",
        "128x128/apps/folder.png",
        "512x512/apps/folder.png",
        "scalable/apps/folder.svg",
        "128x128/apps/image-x-generic.png",
        "unlisted/apps/secret.png",
    ] {
        std::fs::write(root.join(path), b"").unwrap();
    }
    std::fs::write(
        root.join("index.theme"),
        "[Icon Theme]\nDirectories=16x16/apps,128x128/apps,512x512/apps,scalable/apps\n",
    )
    .unwrap();

    let whole = index(&root);
    let theme = Theme::at(root);
    for name in [
        "folder",
        "image-x-generic",
        "secret",
        "missing",
        "text-x-generic",
    ] {
        assert_eq!(
            theme.find(name),
            whole.get(name).cloned(),
            "listed probe, fallback walk and missing name agree for {name}"
        );
    }
}

#[test]
fn scaled_directories_are_probed_and_ranked_by_size() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Theme");
    for sub in ["16x16@2/apps", "128x128@2/apps"] {
        std::fs::create_dir_all(root.join(sub)).unwrap();
        std::fs::write(root.join(sub).join("folder.png"), b"").unwrap();
    }
    std::fs::write(
        root.join("index.theme"),
        "[Icon Theme]\nScaledDirectories=16x16@2/apps,128x128@2/apps\n",
    )
    .unwrap();

    let near = root.join("128x128@2/apps/folder.png");
    let theme = Theme::at(root.clone());
    assert_eq!(theme.find("folder"), Some(near));
    assert_eq!(
        theme.find("folder"),
        index(&root).get("folder").cloned(),
        "a scaled directory matches the full index"
    );
}

#[test]
fn a_theme_without_an_index_keeps_the_walk_results() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Theme");
    for sub in ["16x16/apps", "128x128/apps"] {
        std::fs::create_dir_all(root.join(sub)).unwrap();
        std::fs::write(root.join(sub).join("folder.png"), b"").unwrap();
    }
    let near = root.join("128x128/apps/folder.png");
    let theme = Theme::at(root.clone());
    assert_eq!(theme.find("folder"), Some(near));
    assert_eq!(theme.find("missing"), None);
    assert_eq!(theme.find("folder"), index(&root).get("folder").cloned());
}

#[cfg(unix)]
#[test]
fn symlinked_listed_folders_are_skipped_like_the_walk() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(outside.path().join("apps")).unwrap();
    std::fs::write(outside.path().join("apps/secret.png"), b"").unwrap();
    let root = dir.path().join("Theme");
    std::fs::create_dir_all(&root).unwrap();
    std::os::unix::fs::symlink(outside.path(), root.join("link")).unwrap();
    std::fs::write(
        root.join("index.theme"),
        "[Icon Theme]\nDirectories=link/apps\n",
    )
    .unwrap();

    let theme = Theme::at(root.clone());
    assert_eq!(theme.find("secret"), None);
    assert_eq!(theme.find("secret"), index(&root).get("secret").cloned());
}

#[test]
fn a_name_outside_the_listed_folders_falls_back_to_the_walk() {
    let dir = tempfile::tempdir().unwrap();
    let theme = dir.path().join("Theme");
    for sub in ["16x16/apps", "128x128/apps"] {
        std::fs::create_dir_all(theme.join(sub)).unwrap();
    }
    std::fs::write(theme.join("16x16/apps/other.png"), b"").unwrap();
    let folder = theme.join("128x128/apps/folder.png");
    std::fs::write(&folder, b"").unwrap();
    std::fs::write(
        theme.join("index.theme"),
        "[Icon Theme]\nDirectories=16x16/apps\n",
    )
    .unwrap();

    let theme = Theme::at(theme);
    assert_eq!(
        theme.find("folder"),
        Some(folder),
        "the walk still finds a picture the list does not name"
    );
}

// The first lookup in a fresh theme, against a theme carrying ~6,000 pictures over its
// size/context folders: what the first folder row pays before any picture is cached.
#[test]
#[ignore = "manual benchmark; reports measurements, not a timing threshold"]
fn perf_first_find_in_large_theme() {
    use std::hint::black_box;
    use std::time::Instant;

    let dir = tempfile::tempdir().unwrap();
    let theme_dir = dir.path().join("Theme");
    let sizes = [
        "16x16", "24x24", "32x32", "48x48", "64x64", "128x128", "256x256", "512x512", "scalable",
    ];
    let contexts = [
        "actions",
        "apps",
        "categories",
        "devices",
        "emblems",
        "mimetypes",
        "places",
        "status",
    ];
    let mut directories = Vec::new();
    for size in sizes {
        for context in contexts {
            let sub = format!("{size}/{context}");
            std::fs::create_dir_all(theme_dir.join(&sub)).unwrap();
            directories.push(sub);
        }
    }
    for sub in &directories {
        for i in 0..84 {
            let ext = if i % 2 == 0 { "png" } else { "svg" };
            std::fs::write(theme_dir.join(sub).join(format!("icon-{i:04}.{ext}")), b"").unwrap();
        }
    }
    let vector = theme_dir.join("scalable/apps/folder.svg");
    std::fs::write(&vector, b"").unwrap();
    std::fs::write(theme_dir.join("128x128/apps/folder.png"), b"").unwrap();
    std::fs::write(
        theme_dir.join("index.theme"),
        format!(
            "[Icon Theme]\nName=Theme\nDirectories={}\n",
            directories.join(",")
        ),
    )
    .unwrap();
    for _ in 0..3 {
        assert_eq!(
            black_box(Theme::at(theme_dir.clone()).find("folder")),
            Some(vector.clone()),
            "the scalable vector is the folder picture the timing relies on"
        );
    }
    let mut samples = Vec::with_capacity(21);
    for _ in 0..21 {
        let at = Instant::now();
        let found = Theme::at(theme_dir.clone()).find("folder");
        samples.push(at.elapsed().as_secs_f64() * 1e3);
        assert_eq!(black_box(found), Some(vector.clone()));
    }
    samples.sort_by(f64::total_cmp);
    let median = samples[samples.len() / 2];
    eprintln!(
        "perf_first_find_in_large_theme first find(\"folder\") over {} pictures: \
         median {median:.3} ms",
        directories.len() * 84 + 2
    );
}
