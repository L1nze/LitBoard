//! 文件夹拖放落点。

/// 文件夹拖放目标位置（对齐 Electron 前插、嵌套、后插和根级落点）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderDropMode {
    /// 插在目标文件夹之前（同级排序）。
    Before,
    /// 放入目标文件夹内部作为子文件夹。
    Inside,
    /// 插在目标文件夹之后（同级排序）。
    After,
    /// 移至根目录末尾。
    RootEnd,
}
