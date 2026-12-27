//! 纯 Rust 引文网络三栏视图的状态结构定义（对齐 `literature-mcp` 年份色阶与社区视图）。

/// 引文图节点配色模式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GraphColorMode {
    /// 按发表年份渐变（浅蓝灰 -> 深学术蓝，对齐 `literature-mcp`）。
    #[default]
    ByYear,
    /// 按检测到的引文社区低饱和学术色板区分。
    ByCommunity,
}

impl GraphColorMode {
    /// 切换配色模式。
    pub const fn toggle(self) -> Self {
        match self {
            Self::ByYear => Self::ByCommunity,
            Self::ByCommunity => Self::ByYear,
        }
    }

    /// 返回当前配色模式中文标签。
    pub const fn label(self) -> &'static str {
        match self {
            Self::ByYear => "按年份着色",
            Self::ByCommunity => "按社区着色",
        }
    }
}

/// 单个引文网络节点视图模型。
#[derive(Debug, Clone, PartialEq)]
pub struct GraphNodeView {
    /// 文献 ID（如 `W...` 或 `local:...`）。
    pub id: String,
    /// 完整文献标题。
    pub title: String,
    /// 画布短标签（首位作者姓氏 + 年份，或短标题）。
    pub short_label: String,
    /// 作者摘要串。
    pub authors: String,
    /// 发表年份。
    pub year: Option<i32>,
    /// 期刊或会议名。
    pub venue: String,
    /// 文献摘要。
    pub abstract_text: String,
    /// 全局被引数。
    pub cited_by: i64,
    /// 图内入度（库内被引）。
    pub in_deg: usize,
    /// 图内出度（库内引用）。
    pub out_deg: usize,
    /// PageRank 分值。
    pub page_rank: f64,
    /// 介数关键桥分值。
    pub bridge_score: f64,
    /// 所属引文社区编号。
    pub community: usize,
    /// 是否为种子文献。
    pub seed: bool,
    /// 是否属于前 5 关键桥节点。
    pub is_bridge: bool,
    /// 归一化画布坐标 X（0.0..=1.0）。
    pub norm_x: f32,
    /// 归一化画布坐标 Y（0.0..=1.0）。
    pub norm_y: f32,
    /// 对数缩放后的绘制半径（像素）。
    pub radius: f32,
    /// 是否默认常驻显示标签（种子或高重要度节点）。
    pub show_label: bool,
}

/// 单条有向引文边视图模型（`from` 引用 `to`）。
#[derive(Debug, Clone, PartialEq)]
pub struct GraphEdgeView {
    /// 施引文献 ID。
    pub from: String,
    /// 被引文献 ID。
    pub to: String,
    /// 局部引用强度（0.0..=1.0，决定曲线透明度与线宽）。
    pub strength: f32,
}

/// 纯 Rust 引文网络三栏面板完整状态。
#[derive(Debug, Clone)]
pub struct CitationGraphViewState {
    /// 是否打开全工作区引文网络视图。
    pub open: bool,
    /// 图标题（如主题名）。
    pub title: String,
    /// 已布局完成的节点列表。
    pub nodes: Vec<GraphNodeView>,
    /// 带局部强度权重的有向引文边列表。
    pub edges: Vec<GraphEdgeView>,
    /// 检测到的引文社区总数。
    pub community_count: usize,
    /// 截断前发现的总文献数。
    pub total_nodes: usize,
    /// 截断隐藏的节点数。
    pub hidden_nodes: usize,
    /// 当前选中节点 ID。
    pub selected_node_id: Option<String>,
    /// 当前鼠标悬停节点 ID。
    pub hovered_node_id: Option<String>,
    /// 节点配色模式（年份色阶 / 社区配色）。
    pub color_mode: GraphColorMode,
    /// 左侧文献清单过滤词。
    pub filter_query: String,
    /// 画布缩放倍率（0.55..=2.4）。
    pub zoom: f32,
    /// 画布平移偏移 X（像素）。
    pub pan_x: f32,
    /// 画布平移偏移 Y（像素）。
    pub pan_y: f32,
}

impl CitationGraphViewState {
    /// 为按钮和滚轮应用同一缩放范围。
    pub(crate) fn set_zoom(&mut self, zoom: f32) {
        self.zoom = zoom.clamp(0.55, 2.4);
    }

    /// 恢复初始缩放和平移。
    pub(crate) fn reset_viewport(&mut self) {
        self.zoom = 1.0;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
    }
}

impl Default for CitationGraphViewState {
    fn default() -> Self {
        Self {
            open: false,
            title: "引文网络".into(),
            nodes: Vec::new(),
            edges: Vec::new(),
            community_count: 0,
            total_nodes: 0,
            hidden_nodes: 0,
            selected_node_id: None,
            hovered_node_id: None,
            color_mode: GraphColorMode::ByYear,
            filter_query: String::new(),
            zoom: 1.0,
            pan_x: 0.0,
            pan_y: 0.0,
        }
    }
}
