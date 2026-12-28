//! File categories (video, images, archives, …) for the "By file type" color
//! scheme. Grouping keeps the colors few and clearly distinct, which coloring
//! every extension separately cannot do.

use crate::model::{Node, NodeId, Tree};
use crate::ui::color::Rgb;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Category {
    Folder,
    Video,
    Image,
    Audio,
    Archive,
    Document,
    Code,
    Program,
    Data,
    Other,
}

impl Category {
    #[cfg(test)]
    const ALL: [Category; 10] = [
        Category::Folder,
        Category::Video,
        Category::Image,
        Category::Audio,
        Category::Archive,
        Category::Document,
        Category::Code,
        Category::Program,
        Category::Data,
        Category::Other,
    ];

    pub fn of(node: &Node) -> Self {
        if node.is_dir {
            Category::Folder
        } else {
            with_extension(&node.name, Self::of_extension)
        }
    }

    /// `ext` must be lowercase. Ambiguous extensions go to the more common
    /// meaning (`ts` is TypeScript here, not an MPEG stream).
    fn of_extension(ext: &str) -> Self {
        match ext {
            "mp4" | "mov" | "mkv" | "avi" | "webm" | "m4v" | "wmv" | "flv" | "mpg" | "mpeg"
            | "m2ts" | "mts" | "3gp" | "vob" | "ogv" | "mxf" | "braw" => Category::Video,

            "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "heif" | "avif" | "bmp" | "tif"
            | "tiff" | "svg" | "ico" | "icns" | "raw" | "cr2" | "cr3" | "nef" | "arw" | "dng"
            | "orf" | "rw2" | "raf" | "psd" | "psb" | "ai" | "xcf" | "exr" | "hdr" | "tga" => {
                Category::Image
            }

            "mp3" | "flac" | "wav" | "aac" | "m4a" | "m4b" | "ogg" | "oga" | "opus" | "wma"
            | "aif" | "aiff" | "alac" | "ape" | "mid" | "midi" => Category::Audio,

            "zip" | "rar" | "7z" | "tar" | "gz" | "tgz" | "bz2" | "tbz" | "xz" | "txz" | "zst"
            | "lz" | "lz4" | "lzma" | "br" | "cab" | "iso" | "dmg" | "img" | "vhd" | "vhdx"
            | "vmdk" | "vdi" | "qcow2" | "wim" | "bak" => Category::Archive,

            "pdf" | "doc" | "docx" | "odt" | "rtf" | "txt" | "md" | "tex" | "pages" | "xls"
            | "xlsx" | "ods" | "numbers" | "ppt" | "pptx" | "odp" | "key" | "epub" | "mobi"
            | "fb2" | "djvu" => Category::Document,

            "rs" | "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "cs" | "go" | "java" | "kt"
            | "swift" | "m" | "mm" | "py" | "ipynb" | "rb" | "php" | "pl" | "lua" | "r" | "jl"
            | "js" | "mjs" | "cjs" | "jsx" | "ts" | "tsx" | "vue" | "svelte" | "html" | "htm"
            | "css" | "scss" | "less" | "sh" | "bash" | "zsh" | "ps1" | "bat" | "cmd" | "toml"
            | "yaml" | "yml" | "ini" | "cfg" | "conf" | "map" => Category::Code,

            "exe" | "msi" | "dll" | "sys" | "so" | "dylib" | "a" | "o" | "obj" | "lib" | "rlib"
            | "rmeta" | "pdb" | "class" | "jar" | "war" | "wasm" | "pyc" | "node" | "apk"
            | "aab" | "ipa" | "deb" | "rpm" | "pkg" | "appimage" | "snap" | "flatpak" => {
                Category::Program
            }

            "db" | "db3" | "sqlite" | "sqlite3" | "mdb" | "accdb" | "sql" | "csv" | "tsv"
            | "json" | "jsonl" | "ndjson" | "xml" | "parquet" | "arrow" | "avro" | "h5"
            | "hdf5" | "npy" | "npz" | "safetensors" | "gguf" | "onnx" | "pt" | "pth" | "ckpt"
            | "bin" | "dat" | "pak" | "pack" | "idx" | "log" => Category::Data,

            _ => Category::Other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Category::Folder => "Folders",
            Category::Video => "Video",
            Category::Image => "Images",
            Category::Audio => "Audio",
            Category::Archive => "Archives",
            Category::Document => "Documents",
            Category::Code => "Code",
            Category::Program => "Programs",
            Category::Data => "Data",
            Category::Other => "Other",
        }
    }

    pub fn color(self, colorblind: bool) -> Rgb {
        let (r, g, b) = match (self, colorblind) {
            // Neutrals, so the actual file types stand out.
            (Category::Folder, _) => (97, 108, 128),
            (Category::Other, _) => (122, 113, 106),

            (Category::Video, false) => (122, 87, 199), // violet
            (Category::Image, false) => (62, 133, 64),  // green
            (Category::Audio, false) => (194, 70, 134), // pink
            (Category::Archive, false) => (176, 104, 8), // amber
            (Category::Document, false) => (63, 111, 216), // blue
            (Category::Code, false) => (12, 136, 140),  // teal
            (Category::Program, false) => (196, 66, 52), // red
            (Category::Data, false) => (118, 118, 22),  // olive

            // Okabe–Ito; its black is lightened to stay visible on dark panels.
            (Category::Video, true) => (204, 121, 167),
            (Category::Image, true) => (0, 158, 115),
            (Category::Audio, true) => (213, 94, 0),
            (Category::Archive, true) => (230, 159, 0),
            (Category::Document, true) => (0, 114, 178),
            (Category::Code, true) => (86, 180, 233),
            (Category::Program, true) => (240, 228, 66),
            (Category::Data, true) => (62, 62, 62),
        };
        Rgb(r, g, b)
    }
}

/// Longest extension [`Category::of_extension`] knows ("safetensors").
const MAX_EXT: usize = 11;

/// Calls `f` with the lowercased extension of a file name, or `""` if there is
/// none or it is too long to be a known one. Does not allocate: this runs over
/// every file of the tree.
fn with_extension<T>(name: &str, f: impl FnOnce(&str) -> T) -> T {
    let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
    let mut buf = [0u8; MAX_EXT];
    let Some(lower) = buf.get_mut(..ext.len()) else {
        return f("");
    };
    lower.copy_from_slice(ext.as_bytes());
    lower.make_ascii_lowercase();
    f(std::str::from_utf8(lower).unwrap_or(""))
}

/// Total size of the files of each category in the whole tree, largest first.
/// Categories without files are left out.
pub fn totals(tree: &Tree) -> Vec<(Category, u64)> {
    let mut sums = std::collections::BTreeMap::new();
    for node in tree.nodes.iter().filter(|n| !n.is_dir && n.size > 0) {
        *sums.entry(Category::of(node)).or_insert(0) += node.size;
    }
    let mut out: Vec<(Category, u64)> = sums.into_iter().collect();
    out.sort_by_key(|&(_, size)| std::cmp::Reverse(size));
    out
}

/// Tells how much of one category each file or folder contains.
pub struct CategoryFilter {
    pub category: Category,
    /// By node id: bytes of that category in the node's subtree.
    bytes: Vec<u64>,
}

impl CategoryFilter {
    pub fn new(tree: &Tree, category: Category) -> Self {
        let mut bytes: Vec<u64> = tree
            .nodes
            .iter()
            .map(|n| {
                let own = !n.is_dir && Category::of(n) == category;
                if own { n.size } else { 0 }
            })
            .collect();
        // Parents precede their children (see `aggregate_sizes`).
        for id in (1..bytes.len()).rev() {
            bytes[tree.nodes[id].parent as usize] += bytes[id];
        }
        Self { category, bytes }
    }

    pub fn bytes_in(&self, id: NodeId) -> u64 {
        self.bytes[id as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(name: &str, is_dir: bool) -> Node {
        Node {
            name: name.into(),
            size: 1,
            other_size: 1,
            parent: 0,
            first_child: None,
            next_sibling: None,
            is_dir,
            name_lossy: false,
        }
    }

    #[test]
    fn categorizes_by_the_last_extension_ignoring_case() {
        let of = |name| Category::of(&node(name, false));
        assert_eq!(of("Holiday.MOV"), Category::Video);
        assert_eq!(of("Holiday.mkv"), Category::Video);
        assert_eq!(of("backup.tar.gz"), Category::Archive);
        assert_eq!(of("Résumé.PDF"), Category::Document);
        assert_eq!(of("README"), Category::Other);
        assert_eq!(of("strange.xyz"), Category::Other);
        // The name of a folder says nothing about its content.
        assert_eq!(Category::of(&node("site.zip", true)), Category::Folder);
    }

    #[test]
    fn sums_and_filters_by_category() {
        // root(0) -> [dir(1) -> [a.mp4(2) = 1, b.zip(3) = 1], c.MKV(4) = 1]
        let mut nodes = vec![
            node("root", true),
            node("dir", true),
            node("a.mp4", false),
            node("b.zip", false),
            node("c.MKV", false),
        ];
        nodes[2].parent = 1;
        nodes[3].parent = 1;
        let tree = Tree {
            nodes,
            root: 0,
            root_path: "/r".into(),
            on_disk: false,
        };
        assert_eq!(
            totals(&tree),
            [(Category::Video, 2), (Category::Archive, 1)]
        );
        let filter = CategoryFilter::new(&tree, Category::Video);
        let bytes: Vec<u64> = (0..5).map(|id| filter.bytes_in(id)).collect();
        assert_eq!(bytes, [2, 1, 1, 0, 1]);
    }

    #[test]
    fn unusual_extensions_are_handled() {
        let of = |name| Category::of(&node(name, false));
        assert_eq!(of("model.SafeTensors"), Category::Data);
        assert_eq!(of("x.a-very-long-extension"), Category::Other);
        assert_eq!(of("naïve.café"), Category::Other);
        assert_eq!(of("trailing."), Category::Other);
    }

    #[test]
    fn colors_are_clearly_distinct_in_both_palettes() {
        for colorblind in [false, true] {
            for (i, a) in Category::ALL.into_iter().enumerate() {
                for b in &Category::ALL[i + 1..] {
                    let (ca, cb) = (a.color(colorblind), b.color(colorblind));
                    let distance = [(ca.0, cb.0), (ca.1, cb.1), (ca.2, cb.2)]
                        .map(|(x, y)| x.abs_diff(y) as u32)
                        .iter()
                        .sum::<u32>();
                    assert!(distance >= 50, "{a:?} and {b:?} look alike: {distance}");
                }
            }
        }
    }
}
