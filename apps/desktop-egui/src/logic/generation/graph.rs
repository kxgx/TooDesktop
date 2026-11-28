//! 节点图算法与执行计划编译（P5b）。
//!
//! 对应 TS：
//! - `packages/generation/graph.ts`：`referenceRole` / `newConnectionRole` /
//!   `connectionError` / `planGenerationConnections` / `connectGenerationNodes` /
//!   `changeGenerationCapability` / `duplicateGenerationBranch`；
//! - `packages/generation/project.ts`：`orderedGenerationInputs` / `compileH3Project`；
//! - P5b 新增 `compile_plan`：把整张画布编译为 [`GenerationPlan`]（拓扑序步骤 +
//!   直接依赖 + 输出映射），供整项目/定时生成使用。
//!
//! 所有图算法都是确定性的：同层节点按画布数组顺序（`project.nodes`）稳定输出，
//! 不依赖 `HashMap` 迭代顺序。

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::Serialize;

use crate::logic::generation::job::GenerationAttention;
use crate::logic::generation::project::{
    GenerationEdge, GenerationNode, GenerationNodeKind, GenerationProject, H3GenerationRequest,
    H3Reference, H3Variant, ReferenceKind, MAX_EDGES, MAX_NODES,
};
use crate::logic::generation::GenerationError;

/// 已解析的素材引用（Store 里的真实素材种类）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetRef {
    /// 素材种类。
    pub kind: ReferenceKind,
    /// 素材 id。
    pub asset_id: String,
    /// 素材展示名（错误文案用）。
    pub name: String,
}

/// 编译所需的素材解析器（单节点编译用；计划编译只需要 [`GenerationResolver::asset`]）。
pub trait GenerationResolver {
    /// 按素材 id 解析种类/名称。
    fn asset(&self, asset_id: &str) -> Option<AssetRef>;
    /// 上游生成节点的最新成功输出（必须是视频）。
    fn output(&self, generator_id: &str) -> Option<AssetRef>;
    /// 节点图上的「注意」事件占位（`generationAttention` 由服务层维护）。
    fn attention(&self) -> Option<GenerationAttention> {
        None
    }
}

/// 没有任何素材的解析器（只含文字节点/上游依赖的计划编译）。
#[derive(Debug, Clone, Copy, Default)]
pub struct NoAssets;

impl GenerationResolver for NoAssets {
    fn asset(&self, _asset_id: &str) -> Option<AssetRef> {
        None
    }

    fn output(&self, _generator_id: &str) -> Option<AssetRef> {
        None
    }
}

/// 执行计划里的一条参考（已有素材或上游生成结果）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "source",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum PlanReference {
    /// Store 中已有的素材。
    Asset {
        /// 素材种类。
        kind: ReferenceKind,
        /// 素材 id。
        asset_id: String,
        /// 用途（仅图片参考有首/尾帧）。
        #[serde(skip_serializing_if = "Option::is_none")]
        role: Option<crate::logic::generation::project::EdgeRole>,
    },
    /// 上游生成节点的输出（视频，执行时再解析成素材 id）。
    Upstream {
        /// 上游生成节点 id。
        generator_id: String,
    },
}

/// 执行计划里的一个输出节点。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanOutput {
    /// 结果节点 id。
    pub node_id: String,
    /// 提供视频的生成节点 id。
    pub generator_id: String,
}

/// 执行计划的一步（一个 H3 生成节点）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerationStep {
    /// 生成节点 id。
    pub node_id: String,
    /// 拓扑序号（0 起）。
    pub index: usize,
    /// 直接依赖的生成节点（同一步骤内已完成）。
    pub dependencies: Vec<String>,
    /// 合并后的描述。
    pub prompt: String,
    /// 能力。
    pub variant: H3Variant,
    /// 时长。
    pub duration_seconds: i64,
    /// 画幅。
    pub aspect_ratio: crate::logic::generation::project::AspectRatio,
    /// 分辨率。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolution: Option<crate::logic::generation::project::Resolution>,
    /// 随机种子。
    pub seed: i64,
    /// 参考（已有素材或上游输出）。
    pub references: Vec<PlanReference>,
    /// 消费本生成结果的输出节点。
    pub output_node_ids: Vec<String>,
}

/// 整张画布的执行计划。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerationPlan {
    /// 工程 id。
    pub project_id: String,
    /// 步骤（拓扑序）。
    pub steps: Vec<GenerationStep>,
    /// 输出映射。
    pub outputs: Vec<PlanOutput>,
}

impl GenerationPlan {
    /// 取某一步。
    pub fn step(&self, node_id: &str) -> Option<&GenerationStep> {
        self.steps.iter().find(|step| step.node_id == node_id)
    }

    /// 某一步在全部依赖完成后可编译出的 H3 请求（上游输出由回调解出）。
    pub fn step_request(
        &self,
        node_id: &str,
        resolve_output: &dyn Fn(&str) -> Option<AssetRef>,
    ) -> Result<H3GenerationRequest, GenerationError> {
        let step = self
            .step(node_id)
            .ok_or_else(|| GenerationError::invalid("生成节点不在执行计划中"))?;
        let mut references = Vec::with_capacity(step.references.len());
        for reference in &step.references {
            match reference {
                PlanReference::Asset {
                    kind,
                    asset_id,
                    role,
                } => references.push(H3Reference {
                    kind: *kind,
                    asset_id: asset_id.clone(),
                    role: *role,
                }),
                PlanReference::Upstream { generator_id } => {
                    let asset = resolve_output(generator_id).ok_or_else(|| {
                        GenerationError::invalid("上游节点还没有可用的视频，请先完成上游生成")
                    })?;
                    if asset.kind != ReferenceKind::Video {
                        return Err(GenerationError::invalid(
                            "上游节点还没有可用的视频，请先完成上游生成",
                        ));
                    }
                    references.push(H3Reference {
                        kind: ReferenceKind::Video,
                        asset_id: asset.asset_id,
                        role: None,
                    });
                }
            }
        }
        Ok(H3GenerationRequest {
            project_id: self.project_id.clone(),
            node_id: step.node_id.clone(),
            prompt: step.prompt.clone(),
            variant: step.variant,
            duration_seconds: step.duration_seconds,
            aspect_ratio: step.aspect_ratio,
            resolution: step.resolution,
            seed: step.seed,
            references,
        })
    }
}

/// 批量连接计划（`planGenerationConnections`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionPlan {
    /// 新增连接（无 id，提交时分配）。
    pub connections: Vec<PlannedConnection>,
    /// 已经存在而跳过的连接数。
    pub skipped: usize,
}

/// 一条待新增连接。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedConnection {
    /// 源节点。
    pub source: String,
    /// 目标生成节点。
    pub target: String,
    /// 用途。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<crate::logic::generation::project::EdgeRole>,
}

/// 直接上游输入（按源节点在工程里的顺序；`orderedGenerationInputs`）。
pub fn ordered_inputs<'a>(
    project: &'a GenerationProject,
    node_id: &str,
) -> Vec<(&'a GenerationEdge, &'a GenerationNode)> {
    let edges = project
        .edges
        .iter()
        .filter(|edge| edge.target == node_id)
        .collect::<Vec<_>>();
    project
        .nodes
        .iter()
        .filter_map(|source| {
            edges
                .iter()
                .find(|edge| edge.source == source.id())
                .map(|edge| (*edge, source))
        })
        .collect()
}

/// 连线角色（`referenceRole`）：边上角色 → 旧版图片节点角色 → `reference`。
pub fn reference_role(
    project: &GenerationProject,
    edge: &GenerationEdge,
) -> crate::logic::generation::project::EdgeRole {
    use crate::logic::generation::project::EdgeRole;
    edge.role
        .or_else(|| {
            project
                .node(&edge.source)
                .and_then(|node| node.image_role())
        })
        .unwrap_or(EdgeRole::Reference)
}

/// 新连接的角色（`newConnectionRole`）：只有图片 → 首尾帧生成节点才占用首/尾帧。
pub fn new_connection_role(
    project: &GenerationProject,
    source_id: &str,
    target_id: &str,
) -> Option<crate::logic::generation::project::EdgeRole> {
    use crate::logic::generation::project::EdgeRole;
    let source = project.node(source_id)?;
    if source.kind() != GenerationNodeKind::ImageReference {
        return None;
    }
    let target = project.node(target_id)?;
    let params = target.h3_params()?;
    if params.variant != H3Variant::Fl2va {
        return Some(EdgeRole::Reference);
    }
    let occupied = project
        .edges
        .iter()
        .filter(|edge| edge.target == target_id)
        .map(|edge| reference_role(project, edge))
        .collect::<Vec<_>>();
    Some(if occupied.contains(&EdgeRole::FirstFrame) {
        EdgeRole::LastFrame
    } else {
        EdgeRole::FirstFrame
    })
}

/// 连接校验（`connectionError`）：返回用户文案（`None` = 可以连接）。
pub fn connection_error(
    project: &GenerationProject,
    source_id: &str,
    target_id: &str,
    role: Option<crate::logic::generation::project::EdgeRole>,
    validate_mode: bool,
) -> Option<String> {
    use crate::logic::generation::project::EdgeRole;
    let (Some(source), Some(target)) = (project.node(source_id), project.node(target_id)) else {
        return Some("请选择另一个节点".to_string());
    };
    if source_id == target_id {
        return Some("请选择另一个节点".to_string());
    }
    if project
        .edges
        .iter()
        .any(|edge| edge.source == source_id && edge.target == target_id)
    {
        return Some("这两个节点已经连接".to_string());
    }
    if target.kind() == GenerationNodeKind::Output {
        if source.kind() != GenerationNodeKind::H3Generate {
            return Some("结果节点只能连接视频生成".to_string());
        }
        if project.edges.iter().any(|edge| edge.target == target_id) {
            return Some("一个结果节点只能引用一次生成".to_string());
        }
    } else if target.kind() != GenerationNodeKind::H3Generate {
        return Some("请连接到视频生成节点".to_string());
    }
    if reaches(project, target_id, source_id) {
        return Some("连接不能形成循环".to_string());
    }
    if validate_mode
        && target.kind() == GenerationNodeKind::H3Generate
        && target.h3_params().map(|params| params.variant) == Some(H3Variant::Fl2va)
        && source.kind() != GenerationNodeKind::Prompt
    {
        let image_role = if source.kind() == GenerationNodeKind::ImageReference {
            role.or_else(|| new_connection_role(project, source_id, target_id))
        } else {
            None
        };
        let Some(image_role) = image_role.filter(|role| role.is_frame()) else {
            return Some(
                "首尾帧模式只接受图片，请连接到首帧或尾帧位置，或切换为全参考能力".to_string(),
            );
        };
        if project
            .edges
            .iter()
            .any(|edge| edge.target == target_id && reference_role(project, edge) == image_role)
        {
            let label = match image_role {
                EdgeRole::FirstFrame => "首帧",
                EdgeRole::LastFrame => "尾帧",
                EdgeRole::Reference => "参考",
            };
            return Some(format!("生成任务的{label}已有图片，请在该输入位置更换图片"));
        }
    }
    None
}

fn reaches(project: &GenerationProject, from: &str, wanted: &str) -> bool {
    let mut seen = HashSet::new();
    let mut queue = vec![from.to_string()];
    while let Some(id) = queue.pop() {
        if !seen.insert(id.clone()) {
            continue;
        }
        for edge in project.edges.iter().filter(|edge| edge.source == id) {
            if edge.target == wanted {
                return true;
            }
            queue.push(edge.target.clone());
        }
    }
    false
}

/// 批量连接预检（`planGenerationConnections`）：先规划、全部合法才提交。
pub fn plan_generation_connections(
    project: &GenerationProject,
    source_ids: &[String],
    target_id: &str,
) -> Result<ConnectionPlan, GenerationError> {
    use crate::logic::generation::project::EdgeRole;
    let mut ids = Vec::new();
    let mut seen = HashSet::new();
    for id in source_ids {
        if seen.insert(id.clone()) {
            ids.push(id.clone());
        }
    }
    if ids.is_empty() {
        return Err(GenerationError::invalid("请先选择要连接的节点"));
    }
    if ids.iter().any(|id| id == target_id) {
        return Err(GenerationError::invalid("请选择选区以外的生成节点"));
    }
    let target = project
        .node(target_id)
        .filter(|node| node.kind() == GenerationNodeKind::H3Generate)
        .ok_or_else(|| GenerationError::invalid("请连接到视频生成节点"))?;
    let mut sources = ids
        .iter()
        .map(|id| {
            project
                .node(id)
                .ok_or_else(|| GenerationError::invalid("所选节点已不存在"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    // 视觉阅读顺序：y → x → id（`graph.ts:56`）。
    sources.sort_by(|left, right| {
        left.position()
            .y
            .partial_cmp(&right.position().y)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(
                left.position()
                    .x
                    .partial_cmp(&right.position().x)
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
            .then(left.id().cmp(right.id()))
    });
    let mut working = project.clone();
    let mut connections = Vec::new();
    let mut skipped = 0usize;
    for source in &sources {
        if working
            .edges
            .iter()
            .any(|edge| edge.source == source.id() && edge.target == target_id)
        {
            skipped += 1;
            continue;
        }
        let role = new_connection_role(&working, source.id(), target_id);
        if let Some(error) = connection_error(&working, source.id(), target_id, role, true) {
            return Err(GenerationError::invalid(error));
        }
        let connection = PlannedConnection {
            source: source.id().to_string(),
            target: target_id.to_string(),
            role,
        };
        connections.push(connection.clone());
        working.edges.push(GenerationEdge {
            id: format!("batch-{}", connections.len()),
            source: connection.source,
            target: connection.target,
            role: connection.role,
        });
    }
    if working.edges.len() > MAX_EDGES {
        return Err(GenerationError::invalid(
            "批量连接后将超过画布的 128 条连线上限",
        ));
    }
    let mut counts = [0usize; 3];
    let mut assets = BTreeSet::new();
    for edge in working.edges.iter().filter(|edge| edge.target == target_id) {
        let Some(source) = working.node(&edge.source) else {
            continue;
        };
        if source.kind() == GenerationNodeKind::Prompt {
            continue;
        }
        let index = match source.kind() {
            GenerationNodeKind::ImageReference => 0,
            GenerationNodeKind::AudioReference => 2,
            _ => 1,
        };
        counts[index] += 1;
        if let Some(asset_id) = source.asset_id() {
            let role = if target.h3_params().map(|params| params.variant) == Some(H3Variant::Fl2va)
            {
                reference_role(&working, edge)
            } else {
                EdgeRole::Reference
            };
            let key = format!("{asset_id}:{}", role.as_str());
            if !assets.insert(key) {
                return Err(GenerationError::invalid(
                    "所选节点包含相同用途的重复素材，请移除重复选择",
                ));
            }
        }
    }
    if target.h3_params().map(|params| params.variant) == Some(H3Variant::Ref2va)
        && (counts[0] > 9 || counts[1] > 3 || counts[2] > 3 || counts.iter().sum::<usize>() > 12)
    {
        return Err(GenerationError::invalid(
            "全参考最多连接 9 张图片、3 段视频、3 段音频，总计 12 个素材；请减少选择",
        ));
    }
    Ok(ConnectionPlan {
        connections,
        skipped,
    })
}

/// 批量连接（`connectGenerationNodes`）：预检通过后一次性写入。
pub fn connect_generation_nodes(
    project: &GenerationProject,
    source_ids: &[String],
    target_id: &str,
) -> Result<GenerationProject, GenerationError> {
    let plan = plan_generation_connections(project, source_ids, target_id)?;
    if plan.connections.is_empty() {
        return Ok(project.clone());
    }
    let mut project = project.clone();
    for connection in plan.connections {
        project.edges.push(GenerationEdge {
            id: crate::logic::store::contracts::new_uuid(),
            source: connection.source,
            target: connection.target,
            role: connection.role,
        });
    }
    Ok(project)
}

/// 切换能力（`changeGenerationCapability`）：只重标目标节点的边，不改共享源节点。
pub fn change_generation_capability(
    project: &GenerationProject,
    node_id: &str,
    variant: H3Variant,
) -> Result<GenerationProject, GenerationError> {
    use crate::logic::generation::project::EdgeRole;
    if project.generator(node_id).is_none() {
        return Err(GenerationError::invalid("请选择视频生成节点"));
    }
    let references = project
        .edges
        .iter()
        .filter(|edge| {
            edge.target == node_id
                && project
                    .node(&edge.source)
                    .map(|node| node.kind() != GenerationNodeKind::Prompt)
                    .unwrap_or(false)
        })
        .cloned()
        .collect::<Vec<_>>();
    if variant == H3Variant::Fl2va {
        let invalid = references.len() > 2
            || references.iter().any(|edge| {
                project
                    .node(&edge.source)
                    .map(|node| node.kind() != GenerationNodeKind::ImageReference)
                    .unwrap_or(true)
            });
        if invalid {
            return Err(GenerationError::invalid(
                "首尾帧能力支持最多两张图片，请先断开视频、音频或多余图片的引用",
            ));
        }
    }
    let mut roles: BTreeMap<String, EdgeRole> = BTreeMap::new();
    for edge in &references {
        if variant == H3Variant::Fl2va {
            let role = reference_role(project, edge);
            if role.is_frame() && !roles.values().copied().any(|existing| existing == role) {
                roles.insert(edge.id.clone(), role);
            }
        }
    }
    for edge in &references {
        if roles.contains_key(&edge.id) {
            continue;
        }
        let role = if variant == H3Variant::Ref2va {
            EdgeRole::Reference
        } else if roles
            .values()
            .copied()
            .any(|existing| existing == EdgeRole::FirstFrame)
        {
            EdgeRole::LastFrame
        } else {
            EdgeRole::FirstFrame
        };
        roles.insert(edge.id.clone(), role);
    }
    let mut nodes = project.nodes.clone();
    if let Some(node) = nodes.iter_mut().find(|node| node.id() == node_id) {
        node.set_variant(variant);
    }
    let edges = project
        .edges
        .iter()
        .map(|edge| {
            let Some(role) = roles.get(&edge.id) else {
                return edge.clone();
            };
            let is_image = project
                .node(&edge.source)
                .map(|node| node.kind() == GenerationNodeKind::ImageReference)
                .unwrap_or(false);
            if !is_image {
                return edge.clone();
            }
            GenerationEdge {
                id: edge.id.clone(),
                source: edge.source.clone(),
                target: edge.target.clone(),
                role: Some(*role),
            }
        })
        .collect();
    let mut result = GenerationProject {
        id: project.id.clone(),
        name: project.name.clone(),
        nodes,
        edges,
        viewport: project.viewport,
    };
    result.normalize();
    Ok(result)
}

/// 复制分支（`duplicateGenerationBranch`）。
pub fn duplicate_generation_branch(
    project: &GenerationProject,
    node_id: &str,
) -> Result<(GenerationProject, String), GenerationError> {
    let source = project
        .node(node_id)
        .ok_or_else(|| GenerationError::invalid("所选节点已不存在"))?;
    if project.nodes.len() >= MAX_NODES {
        return Err(GenerationError::invalid("每个画布最多包含 64 个节点"));
    }
    let new_id = crate::logic::store::contracts::new_uuid();
    let base_name = source
        .name()
        .filter(|name| !name.is_empty())
        .unwrap_or("未命名");
    let name = truncate_chars(&format!("{base_name} · 变体"), 120);
    let position = crate::logic::generation::project::CanvasPosition::clamped(
        source.position().x + 330.0,
        source.position().y + 30.0,
    );
    let node = duplicate_node_with_identity(source, &new_id, position, name);
    let incoming = project
        .edges
        .iter()
        .filter(|edge| edge.target == node_id)
        .map(|edge| GenerationEdge {
            id: crate::logic::store::contracts::new_uuid(),
            source: edge.source.clone(),
            target: new_id.clone(),
            role: edge.role,
        })
        .collect::<Vec<_>>();
    if project.edges.len() + incoming.len() > MAX_EDGES {
        return Err(GenerationError::invalid("每个画布最多包含 128 条连线"));
    }
    let mut result = project.clone();
    result.nodes.push(node);
    result.edges.extend(incoming);
    Ok((result, new_id))
}

fn duplicate_node_with_identity(
    source: &GenerationNode,
    id: &str,
    position: crate::logic::generation::project::CanvasPosition,
    name: String,
) -> GenerationNode {
    match source {
        GenerationNode::Prompt { text, .. } => GenerationNode::Prompt {
            id: id.to_string(),
            position,
            name: Some(name),
            result_job_id: None,
            text: text.clone(),
        },
        GenerationNode::ImageReference { asset_id, .. } => GenerationNode::ImageReference {
            id: id.to_string(),
            position,
            name: Some(name),
            result_job_id: None,
            asset_id: asset_id.clone(),
            role: None,
        },
        GenerationNode::VideoReference { asset_id, .. } => GenerationNode::VideoReference {
            id: id.to_string(),
            position,
            name: Some(name),
            result_job_id: None,
            asset_id: asset_id.clone(),
        },
        GenerationNode::AudioReference { asset_id, .. } => GenerationNode::AudioReference {
            id: id.to_string(),
            position,
            name: Some(name),
            result_job_id: None,
            asset_id: asset_id.clone(),
        },
        GenerationNode::H3Generate {
            prompt,
            variant,
            duration_seconds,
            aspect_ratio,
            resolution,
            seed,
            ..
        } => GenerationNode::H3Generate {
            id: id.to_string(),
            position,
            name: Some(name),
            result_job_id: None,
            prompt: prompt.clone(),
            variant: *variant,
            duration_seconds: *duration_seconds,
            aspect_ratio: *aspect_ratio,
            resolution: *resolution,
            seed: *seed,
        },
        GenerationNode::Output { .. } => GenerationNode::Output {
            id: id.to_string(),
            position,
            name: Some(name),
            result_job_id: None,
        },
    }
}

/// 拓扑排序（Kahn；同层按 `project.nodes` 顺序稳定输出）。
pub fn topological_sort(project: &GenerationProject) -> Result<Vec<String>, GenerationError> {
    let mut indegree: BTreeMap<&str, usize> =
        project.nodes.iter().map(|node| (node.id(), 0)).collect();
    for edge in &project.edges {
        if let Some(value) = indegree.get_mut(edge.target.as_str()) {
            *value += 1;
        }
    }
    let mut visited = vec![false; project.nodes.len()];
    let mut order = Vec::with_capacity(project.nodes.len());
    loop {
        let Some(index) = (0..project.nodes.len())
            .find(|index| !visited[*index] && indegree[project.nodes[*index].id()] == 0)
        else {
            break;
        };
        visited[index] = true;
        let id = project.nodes[index].id().to_string();
        for edge in project.edges.iter().filter(|edge| edge.source == id) {
            if let Some(value) = indegree.get_mut(edge.target.as_str()) {
                *value = value.saturating_sub(1);
            }
        }
        order.push(id);
    }
    if order.len() != project.nodes.len() {
        return Err(GenerationError::invalid("连接不能形成循环"));
    }
    Ok(order)
}

/// 全部上游节点（不含自己），按拓扑序返回。
pub fn upstream_closure(
    project: &GenerationProject,
    node_id: &str,
) -> Result<Vec<String>, GenerationError> {
    if project.node(node_id).is_none() {
        return Err(GenerationError::invalid("节点已不存在"));
    }
    let mut ancestors = HashSet::new();
    let mut queue = vec![node_id.to_string()];
    while let Some(id) = queue.pop() {
        for edge in project.edges.iter().filter(|edge| edge.target == id) {
            if ancestors.insert(edge.source.clone()) {
                queue.push(edge.source.clone());
            }
        }
    }
    let order = topological_sort(project)?;
    Ok(order
        .into_iter()
        .filter(|id| ancestors.contains(id))
        .collect())
}

/// 单节点编译（`compileH3Project`）。
pub fn compile_h3_project(
    project: &GenerationProject,
    node_id: &str,
    resolver: &dyn GenerationResolver,
) -> Result<H3GenerationRequest, GenerationError> {
    project.validate()?;
    validate_edges(project, Some(node_id))?;
    let generator = project
        .generator(node_id)
        .ok_or_else(|| GenerationError::invalid("请选择一个 H3 生成节点"))?;
    let params = generator.h3_params().expect("generator() 已过滤 H3 节点");
    let connected = ordered_inputs(project, node_id);
    let prompt = compile_prompt(&connected, params.prompt)?;
    let raws = compile_raw_references(project, &connected, resolver, false)?;
    validate_references(params.variant, &raws)?;
    let references = raws
        .into_iter()
        .map(|raw| match raw {
            RawReference::Asset {
                kind,
                asset_id,
                role,
                ..
            } => H3Reference {
                kind,
                asset_id,
                role: if kind == ReferenceKind::Image {
                    role
                } else {
                    None
                },
            },
            RawReference::Upstream { .. } => unreachable!("单节点编译已解析上游输出"),
        })
        .collect();
    Ok(H3GenerationRequest {
        project_id: project.id.clone(),
        node_id: generator.id().to_string(),
        prompt,
        variant: params.variant,
        duration_seconds: params.duration_seconds,
        aspect_ratio: params.aspect_ratio,
        resolution: params.resolution,
        seed: params.seed,
        references,
    })
}

/// 整图编译为执行计划（P5b 新增）。
///
/// 校验全部连线（以每个生成节点为目标时按首尾帧模式校验）、拓扑排序所有生成节点，
/// 记录步骤之间的直接依赖与结果节点映射；上游生成结果以 [`PlanReference::Upstream`]
/// 表达，执行完依赖后再用 [`GenerationPlan::step_request`] 解析。
pub fn compile_plan(
    project: &GenerationProject,
    resolver: &dyn GenerationResolver,
) -> Result<GenerationPlan, GenerationError> {
    project.validate()?;
    validate_edges(project, None)?;
    let order = topological_sort(project)?;
    let outputs = compile_outputs(project)?;
    let mut steps = Vec::new();
    for node_id in order.iter().filter_map(|id| {
        project
            .generator(id)
            .map(|generator| generator.id().to_string())
    }) {
        let generator = project.generator(&node_id).expect("generator 过滤保证存在");
        let params = generator.h3_params().expect("generator 已过滤 H3 节点");
        let connected = ordered_inputs(project, &node_id);
        let prompt = compile_prompt(&connected, params.prompt)?;
        let raws = compile_raw_references(project, &connected, resolver, true)?;
        validate_references(params.variant, &raws)?;
        let mut dependencies = Vec::new();
        let mut references = Vec::new();
        for raw in raws {
            match raw {
                RawReference::Asset {
                    kind,
                    asset_id,
                    role,
                    ..
                } => references.push(PlanReference::Asset {
                    kind,
                    asset_id,
                    role,
                }),
                RawReference::Upstream { generator_id } => {
                    if !dependencies.contains(&generator_id) {
                        dependencies.push(generator_id.clone());
                    }
                    references.push(PlanReference::Upstream { generator_id });
                }
            }
        }
        let output_node_ids = outputs
            .iter()
            .filter(|output| output.generator_id == node_id)
            .map(|output| output.node_id.clone())
            .collect();
        steps.push(GenerationStep {
            node_id: node_id.clone(),
            index: steps.len(),
            dependencies,
            prompt,
            variant: params.variant,
            duration_seconds: params.duration_seconds,
            aspect_ratio: params.aspect_ratio,
            resolution: params.resolution,
            seed: params.seed,
            references,
            output_node_ids,
        });
    }
    Ok(GenerationPlan {
        project_id: project.id.clone(),
        steps,
        outputs,
    })
}

/// 校验全部连线。`single` 为 `Some(nodeId)` 时只对目标节点启用能力校验
/// （与 `compileH3Project` 一致）；`None` 时对所有生成节点启用。
fn validate_edges(
    project: &GenerationProject,
    single: Option<&str>,
) -> Result<(), GenerationError> {
    for edge in &project.edges {
        let mut reduced = project.clone();
        reduced.edges.retain(|item| item.id != edge.id);
        let role = reference_role(project, edge);
        let validate_mode = match single {
            Some(node_id) => edge.target == node_id,
            None => project
                .node(&edge.target)
                .map(|node| node.kind() == GenerationNodeKind::H3Generate)
                .unwrap_or(false),
        };
        if let Some(error) = connection_error(
            &reduced,
            &edge.source,
            &edge.target,
            Some(role),
            validate_mode,
        ) {
            return Err(GenerationError::invalid(error));
        }
    }
    Ok(())
}

fn compile_outputs(project: &GenerationProject) -> Result<Vec<PlanOutput>, GenerationError> {
    let mut outputs = Vec::new();
    for node in project
        .nodes
        .iter()
        .filter(|node| node.kind() == GenerationNodeKind::Output)
    {
        let owner = project
            .edges
            .iter()
            .find(|edge| edge.target == node.id())
            .map(|edge| edge.source.clone())
            .ok_or_else(|| GenerationError::invalid("结果节点没有连接视频生成"))?;
        if project.generator(&owner).is_none() {
            return Err(GenerationError::invalid("结果节点只能连接视频生成"));
        }
        outputs.push(PlanOutput {
            node_id: node.id().to_string(),
            generator_id: owner,
        });
    }
    Ok(outputs)
}

/// 拼接描述：按节点顺序收集非空文字，再追加生成节点自己的描述（`project.ts:57-59`）。
fn compile_prompt(
    connected: &[(&GenerationEdge, &GenerationNode)],
    own_prompt: Option<&str>,
) -> Result<String, GenerationError> {
    let mut prompts = connected
        .iter()
        .filter_map(|(_, node)| node.text())
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
        .collect::<Vec<_>>();
    if let Some(prompt) = own_prompt
        .map(str::trim)
        .filter(|prompt| !prompt.is_empty())
    {
        prompts.push(prompt.to_string());
    }
    if prompts.is_empty() {
        return Err(GenerationError::invalid(
            "请填写生成描述，或连接已填写的文字节点",
        ));
    }
    Ok(prompts.join("\n\n"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RawReference {
    Asset {
        kind: ReferenceKind,
        asset_id: String,
        role: Option<crate::logic::generation::project::EdgeRole>,
        name: String,
    },
    Upstream {
        generator_id: String,
    },
}

fn compile_raw_references(
    project: &GenerationProject,
    connected: &[(&GenerationEdge, &GenerationNode)],
    resolver: &dyn GenerationResolver,
    plan: bool,
) -> Result<Vec<RawReference>, GenerationError> {
    let mut references = Vec::new();
    for (edge, node) in connected {
        match node.kind() {
            GenerationNodeKind::Prompt => {}
            GenerationNodeKind::H3Generate => {
                if plan {
                    references.push(RawReference::Upstream {
                        generator_id: node.id().to_string(),
                    });
                    continue;
                }
                let asset = resolver
                    .output(node.id())
                    .filter(|asset| asset.kind == ReferenceKind::Video);
                let Some(asset) = asset else {
                    return Err(GenerationError::invalid(
                        "上游节点还没有可用的视频，请先完成上游生成",
                    ));
                };
                references.push(RawReference::Asset {
                    kind: ReferenceKind::Video,
                    asset_id: asset.asset_id,
                    role: None,
                    name: asset.name,
                });
            }
            GenerationNodeKind::Output => {
                let owner = project
                    .edges
                    .iter()
                    .find(|candidate| candidate.target == node.id())
                    .map(|candidate| candidate.source.clone());
                let Some(owner) = owner else {
                    return Err(GenerationError::invalid(
                        "上游节点还没有可用的视频，请先完成上游生成",
                    ));
                };
                if plan {
                    if project.generator(&owner).is_none() {
                        return Err(GenerationError::invalid(
                            "上游节点还没有可用的视频，请先完成上游生成",
                        ));
                    }
                    references.push(RawReference::Upstream {
                        generator_id: owner,
                    });
                    continue;
                }
                let asset = resolver
                    .output(&owner)
                    .filter(|asset| asset.kind == ReferenceKind::Video);
                let Some(asset) = asset else {
                    return Err(GenerationError::invalid(
                        "上游节点还没有可用的视频，请先完成上游生成",
                    ));
                };
                references.push(RawReference::Asset {
                    kind: ReferenceKind::Video,
                    asset_id: asset.asset_id,
                    role: None,
                    name: asset.name,
                });
            }
            kind => {
                let Some(asset_id) = node.asset_id() else {
                    return Err(GenerationError::invalid(
                        "已连接的参考节点没有素材，请选择素材或断开连接",
                    ));
                };
                let asset = resolver.asset(asset_id).ok_or_else(|| {
                    GenerationError::invalid("已连接的参考素材不存在，请重新选择")
                })?;
                let expected =
                    ReferenceKind::from_node_kind(kind).expect("剩余种类都是参考素材节点");
                if asset.kind != expected {
                    return Err(GenerationError::invalid(format!(
                        "{} 不是{}素材",
                        asset.name,
                        expected.label()
                    )));
                }
                let role = if kind == GenerationNodeKind::ImageReference {
                    Some(reference_role(project, edge))
                } else {
                    None
                };
                references.push(RawReference::Asset {
                    kind: expected,
                    asset_id: asset_id.to_string(),
                    role,
                    name: asset.name,
                });
            }
        }
    }
    Ok(references)
}

fn reference_key(variant: H3Variant, raw: &RawReference) -> String {
    match raw {
        RawReference::Asset {
            kind,
            asset_id,
            role,
            ..
        } => {
            let role = if variant == H3Variant::Fl2va {
                role.unwrap_or(crate::logic::generation::project::EdgeRole::Reference)
            } else {
                crate::logic::generation::project::EdgeRole::Reference
            };
            format!("{}:{asset_id}:{}", kind.as_str(), role.as_str())
        }
        RawReference::Upstream { generator_id } => {
            format!("video:upstream:{generator_id}:reference")
        }
    }
}

/// 参考集合校验（去重 + 两种能力的数量/类型约束，`project.ts:77-88`）。
fn validate_references(
    variant: H3Variant,
    references: &[RawReference],
) -> Result<(), GenerationError> {
    use crate::logic::generation::project::EdgeRole;
    let mut seen = HashSet::new();
    for raw in references {
        if !seen.insert(reference_key(variant, raw)) {
            return Err(GenerationError::invalid(
                "同一个素材不能重复作为相同用途的参考，请移除重复引用",
            ));
        }
    }
    let mut images = 0usize;
    let mut reference_images = 0usize;
    let mut frame_roles = HashSet::new();
    let mut videos = 0usize;
    let mut audio = 0usize;
    for raw in references {
        match raw {
            RawReference::Asset { kind, role, .. } => match kind {
                ReferenceKind::Image => {
                    images += 1;
                    let role = role.unwrap_or(EdgeRole::Reference);
                    if role == EdgeRole::Reference {
                        reference_images += 1;
                    } else {
                        frame_roles.insert(role);
                    }
                }
                ReferenceKind::Video => videos += 1,
                ReferenceKind::Audio => audio += 1,
            },
            RawReference::Upstream { .. } => videos += 1,
        }
    }
    if variant == H3Variant::Fl2va {
        if videos > 0 || audio > 0 || reference_images > 0 {
            return Err(GenerationError::invalid("首尾帧模式只接受首帧和尾帧图片"));
        }
        if images > 2 || frame_roles.len() != images {
            return Err(GenerationError::invalid(
                "首尾帧模式最多连接一张首帧和一张尾帧",
            ));
        }
    } else {
        if images > 9 || videos > 3 || audio > 3 || references.len() > 12 {
            return Err(GenerationError::invalid(
                "全参考模式最多使用 9 张图片、3 段视频、3 段音频，总计不超过 12 个文件",
            ));
        }
        if audio > 0 && images == 0 && videos == 0 {
            return Err(GenerationError::invalid(
                "H3 音频参考需要同时连接图片或视频",
            ));
        }
    }
    Ok(())
}

fn truncate_chars(value: &str, max: usize) -> String {
    if value.chars().count() <= max {
        return value.to_string();
    }
    value.chars().take(max).collect()
}

/// 测试/诊断：`BTreeMap` 实现的素材解析器。
#[derive(Debug, Clone, Default)]
pub struct MapResolver {
    /// 素材。
    pub assets: BTreeMap<String, AssetRef>,
    /// 上游输出。
    pub outputs: BTreeMap<String, AssetRef>,
}

impl MapResolver {
    /// 插入素材。
    pub fn with_asset(mut self, id: &str, kind: ReferenceKind, name: &str) -> Self {
        self.assets.insert(
            id.to_string(),
            AssetRef {
                kind,
                asset_id: id.to_string(),
                name: name.to_string(),
            },
        );
        self
    }

    /// 插入上游输出。
    pub fn with_output(mut self, generator: &str, id: &str) -> Self {
        self.outputs.insert(
            generator.to_string(),
            AssetRef {
                kind: ReferenceKind::Video,
                asset_id: id.to_string(),
                name: "output.mp4".to_string(),
            },
        );
        self
    }
}

impl GenerationResolver for MapResolver {
    fn asset(&self, asset_id: &str) -> Option<AssetRef> {
        self.assets.get(asset_id).cloned()
    }

    fn output(&self, generator_id: &str) -> Option<AssetRef> {
        self.outputs.get(generator_id).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::generation::project::{EdgeRole, GenerationProject};
    use serde_json::{json, Value};

    const PROJECT: &str = "77777777-7777-4777-8777-777777777777";
    const P1: &str = "11111111-1111-4111-8111-111111111111";
    const G1: &str = "22222222-2222-4222-8222-222222222222";
    const O1: &str = "33333333-3333-4333-8333-333333333333";
    const P2: &str = "44444444-4444-4444-8444-444444444444";
    const G2: &str = "55555555-5555-4555-8555-555555555555";
    const O2: &str = "66666666-6666-4666-8666-666666666666";
    const E1: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    const E2: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    const E3: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
    const E4: &str = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";
    const E5: &str = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
    const ASSET_A: &str = "aaaaaaaa-0000-4000-8000-000000000001";
    const ASSET_B: &str = "bbbbbbbb-0000-4000-8000-000000000002";
    const ASSET_V: &str = "cccccccc-0000-4000-8000-000000000003";
    const ASSET_M: &str = "dddddddd-0000-4000-8000-000000000004";

    fn prompt_node(id: &str, x: f64, text: &str) -> Value {
        json!({ "id": id, "kind": "prompt", "position": { "x": x, "y": 0 }, "text": text })
    }

    fn generator_node(id: &str, x: f64, variant: &str, prompt: Option<&str>) -> Value {
        let mut value = json!({
            "id": id, "kind": "h3-generate", "position": { "x": x, "y": 0 },
            "variant": variant, "durationSeconds": 6, "aspectRatio": "16:9",
            "resolution": "768p", "seed": 7
        });
        if let Some(prompt) = prompt {
            value["prompt"] = json!(prompt);
        }
        value
    }

    fn output_node(id: &str, x: f64) -> Value {
        json!({ "id": id, "kind": "output", "position": { "x": x, "y": 0 } })
    }

    fn reference_node(
        id: &str,
        x: f64,
        kind: &str,
        asset_id: Option<&str>,
        role: Option<&str>,
    ) -> Value {
        let mut value = json!({
            "id": id, "kind": kind, "position": { "x": x, "y": 0 }, "assetId": asset_id
        });
        if let Some(role) = role {
            value["role"] = json!(role);
        }
        value
    }

    fn edge(id: &str, source: &str, target: &str, role: Option<&str>) -> Value {
        let mut value = json!({ "id": id, "source": source, "target": target });
        if let Some(role) = role {
            value["role"] = json!(role);
        }
        value
    }

    fn project(nodes: Vec<Value>, edges: Vec<Value>) -> GenerationProject {
        GenerationProject::from_json(&json!({
            "id": PROJECT, "name": "p", "nodes": nodes, "edges": edges,
            "viewport": { "x": 0, "y": 0, "zoom": 1 }
        }))
        .unwrap()
    }

    fn chain_project() -> GenerationProject {
        project(
            vec![
                prompt_node(P1, 0.0, "镜头一"),
                generator_node(G1, 100.0, "ref2va", None),
                output_node(O1, 200.0),
                prompt_node(P2, 300.0, "镜头二"),
                generator_node(G2, 400.0, "ref2va", Some("续写")),
                output_node(O2, 500.0),
            ],
            vec![
                edge(E1, P1, G1, None),
                edge(E2, G1, O1, None),
                edge(E3, O1, G2, None),
                edge(E5, P2, G2, None),
                edge(E4, G2, O2, None),
            ],
        )
    }

    #[test]
    fn topological_order_is_stable_and_cycles_are_rejected() {
        let project = chain_project();
        assert_eq!(
            topological_sort(&project).unwrap(),
            vec![P1, G1, O1, P2, G2, O2]
        );

        let mut cyclic = project.clone();
        cyclic.edges.push(GenerationEdge {
            id: "ffffffff-ffff-4fff-8fff-ffffffffffff".into(),
            source: O2.into(),
            target: G1.into(),
            role: None,
        });
        let error = topological_sort(&cyclic).unwrap_err();
        assert_eq!(error.message, "连接不能形成循环");
        assert!(compile_plan(&cyclic, &NoAssets).is_err());
    }

    #[test]
    fn ordered_inputs_follow_node_order_not_edge_order() {
        let image_a = reference_node(
            "10101010-1010-4010-8010-101010101010",
            0.0,
            "image-reference",
            Some(ASSET_A),
            None,
        );
        let image_b = reference_node(
            "20202020-2020-4020-8020-202020202020",
            0.0,
            "image-reference",
            Some(ASSET_B),
            None,
        );
        let project = project(
            vec![
                generator_node(G1, 100.0, "ref2va", None),
                image_b.clone(),
                image_a.clone(),
                prompt_node(P1, 0.0, "文字"),
            ],
            vec![
                edge(
                    "11111111-aaaa-4aaa-8aaa-111111111111",
                    "20202020-2020-4020-8020-202020202020",
                    G1,
                    None,
                ),
                edge(E1, P1, G1, None),
                edge(
                    "22222222-bbbb-4bbb-8bbb-222222222222",
                    "10101010-1010-4010-8010-101010101010",
                    G1,
                    None,
                ),
            ],
        );
        let sources = ordered_inputs(&project, G1)
            .iter()
            .map(|(_, node)| node.id().to_string())
            .collect::<Vec<_>>();
        // 工程节点顺序：G1, image_b, image_a, P1（G1 自身没有指向自己的边）。
        assert_eq!(
            sources,
            vec![
                "20202020-2020-4020-8020-202020202020",
                "10101010-1010-4010-8010-101010101010",
                P1
            ]
        );
        let closure = upstream_closure(&project, G1).unwrap();
        assert_eq!(
            closure,
            vec![
                "20202020-2020-4020-8020-202020202020",
                "10101010-1010-4010-8010-101010101010",
                P1
            ]
        );
    }

    #[test]
    fn connection_errors_match_ts_messages() {
        let project = chain_project();
        assert_eq!(
            connection_error(&project, P1, G1, None, true).as_deref(),
            Some("这两个节点已经连接")
        );
        assert_eq!(
            connection_error(&project, P1, P2, None, true).as_deref(),
            Some("请连接到视频生成节点")
        );
        assert_eq!(
            connection_error(&project, P1, O1, None, true).as_deref(),
            Some("结果节点只能连接视频生成")
        );
        assert_eq!(
            connection_error(&project, G2, O1, None, true).as_deref(),
            Some("一个结果节点只能引用一次生成")
        );
        // O2 → G1 未连接时会形成环（G1 → O1 → G2 → O2），因此拒绝。
        assert_eq!(
            connection_error(&project, O2, G1, None, true).as_deref(),
            Some("连接不能形成循环")
        );
        assert!(connection_error(&project, "missing", P1, None, true).is_some());
    }

    #[test]
    fn fl2va_connection_rules_assign_frame_roles() {
        let image = reference_node(
            "10101010-1010-4010-8010-101010101010",
            0.0,
            "image-reference",
            Some(ASSET_A),
            None,
        );
        let video = reference_node(
            "20202020-2020-4020-8020-202020202020",
            0.0,
            "video-reference",
            Some(ASSET_V),
            None,
        );
        let mut project = project(
            vec![
                image.clone(),
                video.clone(),
                prompt_node(P1, 0.0, "x"),
                generator_node(G1, 100.0, "fl2va", None),
            ],
            vec![],
        );
        let image_id = "10101010-1010-4010-8010-101010101010";
        let video_id = "20202020-2020-4020-8020-202020202020";
        assert_eq!(
            new_connection_role(&project, image_id, G1),
            Some(EdgeRole::FirstFrame)
        );
        assert!(connection_error(&project, video_id, G1, None, true)
            .unwrap()
            .contains("首尾帧模式只接受图片"));

        project.edges.push(GenerationEdge {
            id: E1.into(),
            source: image_id.into(),
            target: G1.into(),
            role: Some(EdgeRole::FirstFrame),
        });
        assert_eq!(
            new_connection_role(&project, image_id, G1),
            Some(EdgeRole::LastFrame)
        );
        let mut second = image.clone();
        second["id"] = json!("30303030-3030-4030-8030-303030303030");
        project
            .nodes
            .push(GenerationNode::from_value(second).unwrap());
        assert!(connection_error(
            &project,
            "30303030-3030-4030-8030-303030303030",
            G1,
            Some(EdgeRole::FirstFrame),
            true
        )
        .unwrap()
        .contains("首帧已有图片"));
    }

    #[test]
    fn plan_compiles_generator_dependencies_and_outputs() {
        let project = chain_project();
        let plan = compile_plan(&project, &NoAssets).unwrap();
        assert_eq!(plan.project_id, PROJECT);
        assert_eq!(plan.steps.len(), 2);
        assert_eq!(plan.steps[0].node_id, G1);
        assert_eq!(plan.steps[0].index, 0);
        assert!(plan.steps[0].dependencies.is_empty());
        assert_eq!(plan.steps[0].prompt, "镜头一");
        assert_eq!(plan.steps[0].output_node_ids, vec![O1]);
        assert_eq!(plan.steps[1].node_id, G2);
        assert_eq!(plan.steps[1].index, 1);
        assert_eq!(plan.steps[1].dependencies, vec![G1]);
        assert_eq!(plan.steps[1].prompt, "镜头二\n\n续写");
        assert_eq!(
            plan.steps[1].references,
            vec![PlanReference::Upstream {
                generator_id: G1.into()
            }]
        );
        assert_eq!(plan.outputs.len(), 2);
        assert_eq!(plan.outputs[0].node_id, O1);
        assert_eq!(plan.outputs[0].generator_id, G1);
        assert_eq!(plan.outputs[1].node_id, O2);
        assert_eq!(plan.outputs[1].generator_id, G2);

        let request = plan
            .step_request(G2, &|generator| {
                assert_eq!(generator, G1);
                Some(AssetRef {
                    kind: ReferenceKind::Video,
                    asset_id: "99999999-9999-4999-8999-999999999999".into(),
                    name: "video.mp4".into(),
                })
            })
            .unwrap();
        assert_eq!(request.project_id, PROJECT);
        assert_eq!(request.node_id, G2);
        assert_eq!(request.prompt, "镜头二\n\n续写");
        assert_eq!(request.references.len(), 1);
        assert_eq!(request.references[0].kind, ReferenceKind::Video);
        plan.step_request(G2, &|_| None).unwrap_err();
    }

    #[test]
    fn plan_rejects_cycles_and_bad_reference_sets() {
        let video = reference_node(
            "20202020-2020-4020-8020-202020202020",
            0.0,
            "video-reference",
            Some(ASSET_V),
            None,
        );
        let fl2va = project(
            vec![
                video,
                prompt_node(P1, 0.0, "x"),
                generator_node(G1, 100.0, "fl2va", None),
            ],
            vec![
                edge(E1, P1, G1, None),
                edge(E2, "20202020-2020-4020-8020-202020202020", G1, None),
            ],
        );
        let resolver = MapResolver::default().with_asset("v", ReferenceKind::Video, "v.mp4");
        let error = compile_plan(&fl2va, &resolver).unwrap_err();
        assert!(
            error.message.contains("首尾帧模式只接受图片"),
            "{}",
            error.message
        );

        let mut nodes = vec![generator_node(G1, 0.0, "ref2va", None)];
        let mut edges = vec![edge(E1, P1, G1, None)];
        nodes.push(prompt_node(P1, 0.0, "x"));
        let assets = (0..10)
            .map(|index| format!("{index:08x}-0000-4000-8000-000000000000"))
            .collect::<Vec<_>>();
        let mut resolver = MapResolver::default();
        for (index, id) in assets.iter().enumerate() {
            nodes.push(reference_node(
                &format!("{}{}", "a", &id[1..]),
                index as f64,
                "image-reference",
                Some(id),
                None,
            ));
            resolver = resolver.with_asset(id, ReferenceKind::Image, "cat.png");
            edges.push(edge(
                &crate::logic::store::contracts::new_uuid(),
                &format!("{}{}", "a", &id[1..]),
                G1,
                None,
            ));
        }
        let too_many = project(nodes, edges);
        let error = compile_plan(&too_many, &resolver).unwrap_err();
        assert!(error.message.contains("9 张图片"), "{}", error.message);
    }

    #[test]
    fn compile_h3_project_joins_prompts_and_references() {
        let image = reference_node(
            "10101010-1010-4010-8010-101010101010",
            0.0,
            "image-reference",
            Some(ASSET_A),
            None,
        );
        let video = reference_node(
            "20202020-2020-4020-8020-202020202020",
            0.0,
            "video-reference",
            Some(ASSET_V),
            None,
        );
        let audio = reference_node(
            "30303030-3030-4030-8030-303030303030",
            0.0,
            "audio-reference",
            Some(ASSET_M),
            None,
        );
        let project = project(
            vec![
                prompt_node(P1, 0.0, "  镜头一  "),
                image,
                video,
                audio,
                generator_node(G1, 100.0, "ref2va", Some("  补充  ")),
                output_node(O1, 200.0),
            ],
            vec![
                edge(E1, P1, G1, None),
                edge(
                    "11111111-aaaa-4aaa-8aaa-111111111111",
                    "10101010-1010-4010-8010-101010101010",
                    G1,
                    None,
                ),
                edge(
                    "22222222-bbbb-4bbb-8bbb-222222222222",
                    "20202020-2020-4020-8020-202020202020",
                    G1,
                    None,
                ),
                edge(
                    "33333333-cccc-4ccc-8ccc-333333333333",
                    "30303030-3030-4030-8030-303030303030",
                    G1,
                    None,
                ),
            ],
        );
        let resolver = MapResolver::default()
            .with_asset(ASSET_A, ReferenceKind::Image, "cat.png")
            .with_asset(ASSET_V, ReferenceKind::Video, "dog.mp4")
            .with_asset(ASSET_M, ReferenceKind::Audio, "voice.wav");
        let request = compile_h3_project(&project, G1, &resolver).unwrap();
        assert_eq!(request.prompt, "镜头一\n\n补充");
        assert_eq!(request.references.len(), 3);
        assert_eq!(request.references[0].kind, ReferenceKind::Image);
        assert_eq!(request.references[0].role, Some(EdgeRole::Reference));
        assert_eq!(request.references[1].kind, ReferenceKind::Video);
        assert_eq!(request.references[2].kind, ReferenceKind::Audio);
    }

    #[test]
    fn compile_h3_project_rejects_bad_inputs() {
        let image = reference_node(
            "10101010-1010-4010-8010-101010101010",
            0.0,
            "image-reference",
            Some(ASSET_A),
            None,
        );
        let project_with = |nodes: Vec<Value>, edges: Vec<Value>| project(nodes, edges);
        let resolver = MapResolver::default()
            .with_asset(ASSET_A, ReferenceKind::Video, "not-image.mp4")
            .with_asset(ASSET_M, ReferenceKind::Audio, "voice.wav")
            .with_asset(ASSET_V, ReferenceKind::Video, "v.mp4");

        let mismatch = project_with(
            vec![
                prompt_node(P1, 0.0, "x"),
                image.clone(),
                generator_node(G1, 100.0, "ref2va", None),
            ],
            vec![
                edge(E1, P1, G1, None),
                edge(E2, "10101010-1010-4010-8010-101010101010", G1, None),
            ],
        );
        let error = compile_h3_project(&mismatch, G1, &resolver).unwrap_err();
        assert!(error.message.contains("不是图片素材"), "{}", error.message);

        let empty_asset = project_with(
            vec![
                prompt_node(P1, 0.0, "x"),
                reference_node(
                    "10101010-1010-4010-8010-101010101010",
                    0.0,
                    "image-reference",
                    None,
                    None,
                ),
                generator_node(G1, 100.0, "ref2va", None),
            ],
            vec![
                edge(E1, P1, G1, None),
                edge(E2, "10101010-1010-4010-8010-101010101010", G1, None),
            ],
        );
        let error = compile_h3_project(&empty_asset, G1, &resolver).unwrap_err();
        assert!(error.message.contains("没有素材"), "{}", error.message);

        let no_prompt = project_with(vec![generator_node(G1, 0.0, "ref2va", None)], vec![]);
        let error = compile_h3_project(&no_prompt, G1, &resolver).unwrap_err();
        assert!(error.message.contains("生成描述"), "{}", error.message);

        let audio_only = project_with(
            vec![
                prompt_node(P1, 0.0, "x"),
                reference_node(
                    "30303030-3030-4030-8030-303030303030",
                    0.0,
                    "audio-reference",
                    Some(ASSET_M),
                    None,
                ),
                generator_node(G1, 100.0, "ref2va", None),
            ],
            vec![
                edge(E1, P1, G1, None),
                edge(E2, "30303030-3030-4030-8030-303030303030", G1, None),
            ],
        );
        let error = compile_h3_project(&audio_only, G1, &resolver).unwrap_err();
        assert!(error.message.contains("音频参考"), "{}", error.message);
    }

    #[test]
    fn duplicate_and_fl2va_reference_limits() {
        let resolver = MapResolver::default()
            .with_asset(ASSET_A, ReferenceKind::Image, "a.png")
            .with_asset(ASSET_V, ReferenceKind::Video, "v.mp4");
        let mut nodes = vec![
            prompt_node(P1, 0.0, "x"),
            generator_node(G1, 100.0, "ref2va", None),
            output_node(O1, 200.0),
        ];
        let mut edges = vec![edge(E1, P1, G1, None), edge(E2, G1, O1, None)];
        for index in 0..2 {
            let id = format!("{index:08x}-1111-4111-8111-111111111111");
            nodes.push(reference_node(
                &id,
                index as f64,
                "image-reference",
                Some(ASSET_A),
                None,
            ));
            edges.push(edge(
                &crate::logic::store::contracts::new_uuid(),
                &id,
                G1,
                None,
            ));
        }
        let duplicate = project(nodes, edges);
        let error = compile_h3_project(&duplicate, G1, &resolver).unwrap_err();
        assert!(error.message.contains("重复"), "{}", error.message);

        // 首尾帧不能接视频。
        let mut nodes = vec![
            prompt_node(P1, 0.0, "x"),
            reference_node(
                "20202020-2020-4020-8020-202020202020",
                0.0,
                "video-reference",
                Some(ASSET_V),
                None,
            ),
            generator_node(G1, 100.0, "fl2va", None),
        ];
        let fl2va = project(
            nodes.drain(..).collect(),
            vec![
                edge(E1, P1, G1, None),
                edge(E2, "20202020-2020-4020-8020-202020202020", G1, None),
            ],
        );
        let error = compile_h3_project(&fl2va, G1, &resolver).unwrap_err();
        assert!(
            error.message.contains("首尾帧模式只接受图片"),
            "{}",
            error.message
        );
    }

    #[test]
    fn single_compile_resolves_upstream_outputs() {
        let resolver =
            MapResolver::default().with_output(G1, "99999999-9999-4999-8999-999999999999");
        let project = chain_project();
        let request = compile_h3_project(&project, G2, &resolver).unwrap();
        assert_eq!(request.references.len(), 1);
        assert_eq!(request.references[0].kind, ReferenceKind::Video);
        assert_eq!(
            request.references[0].asset_id,
            "99999999-9999-4999-8999-999999999999"
        );
        let error = compile_h3_project(&project, G2, &MapResolver::default()).unwrap_err();
        assert!(error.message.contains("上游节点"), "{}", error.message);
    }

    #[test]
    fn connection_planning_and_capability_switch() {
        let image_a = reference_node(
            "10101010-1010-4010-8010-101010101010",
            10.0,
            "image-reference",
            Some(ASSET_A),
            None,
        );
        let image_b = reference_node(
            "20202020-2020-4020-8020-202020202020",
            5.0,
            "image-reference",
            Some(ASSET_B),
            None,
        );
        let project = project(
            vec![
                image_a,
                image_b,
                prompt_node(P1, 0.0, "x"),
                generator_node(G1, 100.0, "fl2va", None),
            ],
            vec![edge(E1, P1, G1, None)],
        );
        let plan = plan_generation_connections(
            &project,
            &[
                "10101010-1010-4010-8010-101010101010".into(),
                "20202020-2020-4020-8020-202020202020".into(),
            ],
            G1,
        )
        .unwrap();
        // 先按 y 排序：image_b(y=5) 先拿首帧，image_a 拿尾帧。
        assert_eq!(plan.connections.len(), 2);
        assert_eq!(
            plan.connections[0].source,
            "20202020-2020-4020-8020-202020202020"
        );
        assert_eq!(plan.connections[0].role, Some(EdgeRole::FirstFrame));
        assert_eq!(plan.connections[1].role, Some(EdgeRole::LastFrame));
        let connected = connect_generation_nodes(
            &project,
            &plan
                .connections
                .iter()
                .map(|c| c.source.clone())
                .collect::<Vec<_>>(),
            G1,
        )
        .unwrap();
        assert_eq!(connected.edges.len(), 3);
        assert!(connected.validate().is_ok());

        let switched = change_generation_capability(&connected, G1, H3Variant::Ref2va).unwrap();
        assert_eq!(
            switched.generator(G1).unwrap().h3_params().unwrap().variant,
            H3Variant::Ref2va
        );
        assert!(switched
            .edges
            .iter()
            .filter(|edge| {
                edge.target == G1
                    && switched
                        .node(&edge.source)
                        .is_some_and(|node| node.kind() == GenerationNodeKind::ImageReference)
            })
            .all(|edge| edge.role == Some(EdgeRole::Reference)));
        assert!(change_generation_capability(&switched, G1, H3Variant::Fl2va).is_ok());
    }

    #[test]
    fn duplicate_branch_copies_node_and_incoming_edges() {
        let project = chain_project();
        let (duplicated, node_id) = duplicate_generation_branch(&project, G2).unwrap();
        assert_eq!(duplicated.nodes.len(), project.nodes.len() + 1);
        // G2 有两条入边（O1→G2、P2→G2），复制后各加一条。
        assert_eq!(duplicated.edges.len(), project.edges.len() + 2);
        let node = duplicated.node(&node_id).unwrap();
        assert_eq!(node.position().x, 400.0 + 330.0);
        assert_eq!(node.name(), Some("未命名 · 变体"));
        assert!(node.result_job_id().is_none());
        assert!(duplicate_generation_branch(&duplicated, "missing").is_err());
    }
}
