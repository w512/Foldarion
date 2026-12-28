//! The icons of the UI: Lucide (https://lucide.dev, ISC) SVG files that come
//! with `gpui-kit`. Only the listed ones are put into the binary.

pub use gpui_kit::assets::IconName;
use gpui_kit::assets::icon_assets;
use gpui_kit::{AssetSource, Result, SharedString};
use std::borrow::Cow;

icon_assets!(
    OwnIcons,
    [
        ArrowUp,
        ChevronDown,
        ChevronRight,
        CircleX,
        Copy,
        Database,
        Ellipsis,
        ExternalLink,
        File,
        Folder,
        FolderOpen,
        FolderSearch,
        HardDrive,
        RefreshCw,
        Search,
        Trash,
        TriangleAlert,
        X,
    ]
);

/// Our icons plus those that the components of `gpui-kit` draw themselves.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match OwnIcons.load(path)? {
            Some(icon) => Ok(Some(icon)),
            None => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_are_embedded() {
        for icon in [IconName::FolderSearch, IconName::HardDrive, IconName::Check] {
            assert!(Assets.load(&icon.path()).unwrap().is_some());
        }
    }
}
