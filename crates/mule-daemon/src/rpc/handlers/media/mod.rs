// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach" & Antigravity

pub mod indexers;
pub mod library;
pub mod releases;
pub mod subtitles;

pub use self::indexers::*;
pub use self::library::*;
pub use self::releases::*;
pub use self::subtitles::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_delete_media_paths_removes_series_folder_by_root_match() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let series_root = tmp.path().join("Series");
        let show_dir = series_root.join("Mi Serie (2024) [tvdbid-99999]");
        let season_dir = show_dir.join("Season 01");
        std::fs::create_dir_all(&season_dir).expect("create_dir_all");
        let ep_file = season_dir.join("Mi Serie S01E01.mkv");
        std::fs::write(&ep_file, b"video").expect("write");

        let count = delete_media_paths_from_storage(
            vec![ep_file.clone()],
            Some((
                series_root.clone(),
                "Mi Serie".to_string(),
                Some(2024),
                Some(99999),
                None,
            )),
            tmp.path().to_path_buf(),
            false,
            false,
        )
        .await
        .expect("delete_media_paths_from_storage");

        assert_eq!(count, 2);
        assert!(!show_dir.exists());
    }

    #[tokio::test]
    async fn test_delete_media_paths_rejects_local_nas_root_when_nfs_required() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let series_root = tmp.path().join("Series");
        let show_dir = series_root.join("Serie Protegida");
        std::fs::create_dir_all(&show_dir).expect("create_dir_all");

        let res = delete_media_paths_from_storage(
            Vec::new(),
            Some((
                series_root,
                "Serie Protegida".to_string(),
                None,
                None,
                None,
            )),
            tmp.path().to_path_buf(),
            true,
            false,
        )
        .await;

        assert!(res.is_err());
        assert!(show_dir.exists());
    }
}
