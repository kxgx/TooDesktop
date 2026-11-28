//! `generation_projects` / `generation_jobs` 的持久化（P5b）。
//!
//! 逐条对照 `packages/core/store.ts:420-450`，**表结构不变**（仍由 `store.rs` 的
//! `CREATE TABLE IF NOT EXISTS` 建表，DDL 与 TS 逐字相同）：
//!
//! - `generationProjects()`：`ORDER BY updated_at DESC`，逐行 `generationProjectSchema.parse`；
//! - `generationProject(id)`：不存在 → `generation_project_missing`「AI 创作项目不存在」；
//! - `saveGenerationProject()`：校验 + 素材预检 + `INSERT OR REPLACE`，返回 `{project, updatedAt}`；
//! - `generationJobs()`：`ORDER BY updated_at DESC`，逐行校验；
//! - `saveGenerationJob()`：校验后以 `job.updatedAt` 作为行更新时间；
//! - `failInterruptedGenerationJobs()`：上次退出时未结束的任务标记为失败。

use rusqlite::{params, OptionalExtension};
use serde_json::Value;

use super::{Store, StoreError};
use crate::logic::generation::job::GenerationJob;
use crate::logic::generation::project::{GenerationProject, GenerationProjectRecord};
use crate::logic::store::contracts::now_iso;

/// 工程不存在（`store.ts:426`）。
pub const CODE_GENERATION_PROJECT_MISSING: &str = "generation_project_missing";
/// 工程不存在文案。
pub const MSG_GENERATION_PROJECT_MISSING: &str = "AI 创作项目不存在";
/// 中断任务的阶段文案（`store.ts:448`）。
pub const MSG_INTERRUPTED_STAGE: &str = "上次运行被中断";
/// 中断任务的错误文案。
pub const MSG_INTERRUPTED_ERROR: &str = "TooDesktop 在生成完成前退出，请重新生成";

impl Store {
    /// 全部 AI 创作工程（`generationProjects()`）。
    pub fn generation_projects(&self) -> Result<Vec<GenerationProjectRecord>, StoreError> {
        let mut statement = self
            .db
            .prepare("SELECT data,updated_at FROM generation_projects ORDER BY updated_at DESC")
            .map_err(StoreError::database)?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(StoreError::database)?;
        let mut projects = Vec::new();
        for row in rows {
            let (raw, updated_at) = row.map_err(StoreError::database)?;
            let value: Value = serde_json::from_str(&raw).map_err(StoreError::invalid_data)?;
            projects.push(GenerationProjectRecord {
                project: GenerationProject::from_json(&value)?,
                updated_at,
            });
        }
        Ok(projects)
    }

    /// 单个工程（`generationProject(id)`）。
    pub fn generation_project(&self, id: &str) -> Result<GenerationProject, StoreError> {
        let raw: Option<String> = self
            .db
            .query_row(
                "SELECT data FROM generation_projects WHERE id=?1",
                [id],
                |row| row.get(0),
            )
            .optional()
            .map_err(StoreError::database)?;
        let Some(raw) = raw else {
            return Err(StoreError::new(
                CODE_GENERATION_PROJECT_MISSING,
                MSG_GENERATION_PROJECT_MISSING,
            ));
        };
        let value: Value = serde_json::from_str(&raw).map_err(StoreError::invalid_data)?;
        Ok(GenerationProject::from_json(&value)?)
    }

    /// 保存工程（`saveGenerationProject()`）：校验 + 素材预检 + `INSERT OR REPLACE`。
    pub fn save_generation_project(
        &self,
        project: &GenerationProject,
    ) -> Result<GenerationProjectRecord, StoreError> {
        let mut parsed = project.clone();
        parsed.normalize();
        parsed.validate()?;
        for node in &parsed.nodes {
            if let Some(asset_id) = node.asset_id() {
                self.asset(asset_id)?;
            }
        }
        let json = serde_json::to_string(&parsed).map_err(StoreError::invalid_data)?;
        let now = now_iso();
        self.db
            .execute(
                "INSERT OR REPLACE INTO generation_projects VALUES (?1, ?2, ?3)",
                params![parsed.id, json, now],
            )
            .map_err(StoreError::database)?;
        Ok(GenerationProjectRecord {
            project: parsed,
            updated_at: now,
        })
    }

    /// 删除工程（`deleteGenerationProject(id)`；不存在也不报错）。
    pub fn delete_generation_project(&self, id: &str) -> Result<(), StoreError> {
        self.db
            .execute("DELETE FROM generation_projects WHERE id=?1", [id])
            .map_err(StoreError::database)?;
        Ok(())
    }

    /// 全部生成任务（`generationJobs()`）。
    pub fn generation_jobs(&self) -> Result<Vec<GenerationJob>, StoreError> {
        let mut statement = self
            .db
            .prepare("SELECT data FROM generation_jobs ORDER BY updated_at DESC")
            .map_err(StoreError::database)?;
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(StoreError::database)?;
        let mut jobs = Vec::new();
        for row in rows {
            let raw = row.map_err(StoreError::database)?;
            let value: Value = serde_json::from_str(&raw).map_err(StoreError::invalid_data)?;
            let job: GenerationJob =
                serde_json::from_value(value).map_err(StoreError::invalid_data)?;
            job.validate()?;
            jobs.push(job);
        }
        Ok(jobs)
    }

    /// 保存任务（`saveGenerationJob()`）：行更新时间取 `job.updatedAt`。
    pub fn save_generation_job(&self, job: &GenerationJob) -> Result<GenerationJob, StoreError> {
        job.validate()?;
        let json = serde_json::to_string(job).map_err(StoreError::invalid_data)?;
        self.db
            .execute(
                "INSERT OR REPLACE INTO generation_jobs VALUES (?1, ?2, ?3)",
                params![job.id, json, job.updated_at],
            )
            .map_err(StoreError::database)?;
        Ok(job.clone())
    }

    /// 上次退出时未结束的任务统一标记失败（`failInterruptedGenerationJobs()`）。
    pub fn fail_interrupted_generation_jobs(&self) -> Result<(), StoreError> {
        let jobs = self.generation_jobs()?;
        for job in jobs.into_iter().filter(|job| job.state.is_active()) {
            let mut failed = job;
            failed.state = crate::logic::generation::job::GenerationJobState::Failed;
            failed.progress = failed.progress.min(0.99);
            failed.stage = MSG_INTERRUPTED_STAGE.to_string();
            failed.error = Some(MSG_INTERRUPTED_ERROR.to_string());
            failed.updated_at = now_iso();
            self.save_generation_job(&failed)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::generation::job::{
        GenerationJobState, GenerationPackageRef, PreparationRecord,
    };
    use crate::logic::generation::project::{
        create_generation_project, new_generation_node, CanvasPosition, GenerationNodeKind,
        GenerationProject, H3GenerationRequest, H3Reference, H3Variant, ReferenceKind,
    };
    use crate::logic::store::StoreOptions;
    use rusqlite::Connection;
    use serde_json::json;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/test-tmp")
            .join(format!(
                "generation-store-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn open_store(root: &Path) -> Store {
        Store::open_with(root, StoreOptions::primary()).unwrap()
    }

    fn image_id() -> String {
        "88888888-8888-4888-8888-888888888888".to_string()
    }

    fn seed_image(store: &Store) -> String {
        let id = image_id();
        std::fs::write(store.root().join("assets").join("cat.png"), b"png").unwrap();
        store
            .insert_asset(
                &id,
                "cat.png",
                &json!({
                    "id": id, "name": "cat.png", "kind": "image", "bytes": 3,
                    "width": 1, "height": 1, "durationMs": null,
                    "createdAt": "2026-11-28T10:00:00.000Z",
                    "url": format!("too-asset://media/{id}"),
                    "thumbnail": format!("too-asset://media/{id}/thumb"),
                    "source": "import"
                }),
            )
            .unwrap();
        id
    }

    fn project_with_image(store: &Store) -> GenerationProject {
        let asset = seed_image(store);
        let mut project = create_generation_project("测试");
        let generator = project
            .nodes
            .iter()
            .find(|node| node.kind() == GenerationNodeKind::H3Generate)
            .unwrap()
            .id()
            .to_string();
        let image = new_generation_node(
            GenerationNodeKind::ImageReference,
            CanvasPosition::new(10.0, 10.0),
        );
        let image_id = image.id().to_string();
        project.nodes.push(image);
        if let Some(crate::logic::generation::GenerationNode::ImageReference { asset_id, .. }) =
            project.nodes.last_mut()
        {
            *asset_id = Some(asset);
        }
        project
            .edges
            .push(crate::logic::generation::GenerationEdge {
                id: crate::logic::store::contracts::new_uuid(),
                source: image_id,
                target: generator,
                role: None,
            });
        project
    }

    fn request(project_id: &str, node_id: &str) -> H3GenerationRequest {
        H3GenerationRequest {
            project_id: project_id.into(),
            node_id: node_id.into(),
            prompt: "一只猫".into(),
            variant: H3Variant::Fl2va,
            duration_seconds: 6,
            aspect_ratio: crate::logic::generation::AspectRatio::Ratio16x9,
            resolution: Some(crate::logic::generation::Resolution::P768),
            seed: 7,
            references: vec![H3Reference {
                kind: ReferenceKind::Image,
                asset_id: image_id(),
                role: None,
            }],
        }
    }

    fn job(project_id: &str, node_id: &str) -> GenerationJob {
        let mut job = GenerationJob::queued(
            project_id,
            node_id,
            request(project_id, node_id),
            GenerationPackageRef {
                id: "minimax-h3-native".into(),
                version: "1.0.7".into(),
            },
            "等待本地生成引擎",
        );
        job.preparation = Some(PreparationRecord {
            version: "h3-intent-1".into(),
            model: "qwen".into(),
            digest: "digest".into(),
            prompt: "subject_definitions:\n".into(),
            key: "a".repeat(64),
            cached: true,
            duration_ms: 1.5,
        });
        job
    }

    #[test]
    fn project_round_trip_and_delete() {
        let root = temp_dir("projects");
        let store = open_store(&root);
        let project = project_with_image(&store);
        let record = store.save_generation_project(&project).unwrap();
        assert_eq!(record.project.id, project.id);
        assert!(!record.updated_at.is_empty());
        let projects = store.generation_projects().unwrap();
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].project.id, project.id);
        let loaded = store.generation_project(&project.id).unwrap();
        assert_eq!(loaded, record.project);
        store.delete_generation_project(&project.id).unwrap();
        assert!(store.generation_projects().unwrap().is_empty());
        assert_eq!(
            store.generation_project(&project.id).unwrap_err().code,
            CODE_GENERATION_PROJECT_MISSING
        );
        // 删除不存在不报错。
        store.delete_generation_project(&project.id).unwrap();
    }

    #[test]
    fn project_validation_and_asset_preflight() {
        let root = temp_dir("project-invalid");
        let store = open_store(&root);
        let project = create_generation_project("测试");
        let mut broken = project.clone();
        broken.nodes.clear();
        assert_eq!(
            store.save_generation_project(&broken).unwrap_err().code,
            "invalid_request"
        );

        let mut missing_asset = project.clone();
        let image = new_generation_node(
            GenerationNodeKind::ImageReference,
            CanvasPosition::new(0.0, 0.0),
        );
        let image_id = image.id().to_string();
        missing_asset.nodes.push(image);
        if let Some(crate::logic::generation::GenerationNode::ImageReference { asset_id, .. }) =
            missing_asset.nodes.last_mut()
        {
            *asset_id = Some("99999999-9999-4999-8999-999999999999".into());
        }
        missing_asset
            .edges
            .push(crate::logic::generation::GenerationEdge {
                id: crate::logic::store::contracts::new_uuid(),
                source: image_id,
                target: missing_asset
                    .nodes
                    .iter()
                    .find(|node| node.kind() == GenerationNodeKind::H3Generate)
                    .unwrap()
                    .id()
                    .to_string(),
                role: None,
            });
        assert_eq!(
            store
                .save_generation_project(&missing_asset)
                .unwrap_err()
                .code,
            "asset_missing"
        );
    }

    #[test]
    fn jobs_round_trip_and_interrupted_recovery() {
        let root = temp_dir("jobs");
        let store = open_store(&root);
        let project = create_generation_project("测试");
        let generator = project
            .nodes
            .iter()
            .find(|node| node.kind() == GenerationNodeKind::H3Generate)
            .unwrap()
            .id()
            .to_string();
        store.save_generation_project(&project).unwrap();
        let queued = job(&project.id, &generator);
        store.save_generation_job(&queued).unwrap();
        let mut running = job(&project.id, &generator);
        running.state = GenerationJobState::Running;
        running.progress = 0.5;
        store.save_generation_job(&running).unwrap();
        let mut succeeded = job(&project.id, &generator);
        succeeded.state = GenerationJobState::Succeeded;
        succeeded.progress = 1.0;
        succeeded.output_asset_id = Some("11111111-1111-4111-8111-111111111111".into());
        store.save_generation_job(&succeeded).unwrap();

        let jobs = store.generation_jobs().unwrap();
        assert_eq!(jobs.len(), 3);
        assert!(jobs.iter().any(|job| job.id == queued.id));
        let loaded = jobs.iter().find(|job| job.id == running.id).unwrap();
        assert_eq!(loaded.preparation.as_ref().unwrap().key, "a".repeat(64));

        store.fail_interrupted_generation_jobs().unwrap();
        let jobs = store.generation_jobs().unwrap();
        for job in jobs
            .iter()
            .filter(|job| job.id == queued.id || job.id == running.id)
        {
            assert_eq!(job.state, GenerationJobState::Failed);
            assert_eq!(job.stage, MSG_INTERRUPTED_STAGE);
            assert_eq!(job.error.as_deref(), Some(MSG_INTERRUPTED_ERROR));
            assert!(job.progress <= 0.99);
        }
        assert_eq!(
            jobs.iter()
                .find(|job| job.id == succeeded.id)
                .unwrap()
                .state,
            GenerationJobState::Succeeded
        );
    }

    #[test]
    fn invalid_rows_are_reported_as_invalid_data() {
        let root = temp_dir("invalid-row");
        let store = open_store(&root);
        let project = create_generation_project("测试");
        let connection = Connection::open(store.path()).unwrap();
        connection
            .execute(
                "INSERT OR REPLACE INTO generation_projects VALUES (?1, ?2, ?3)",
                params!["broken", "{\"id\":1}", "2026-11-28T10:00:00.000Z"],
            )
            .unwrap();
        let error = store.generation_projects().unwrap_err();
        assert_eq!(error.code, "invalid_request");

        let job = job(&project.id, &project.nodes[1].id());
        let mut value = serde_json::to_value(&job).unwrap();
        value["unknown"] = json!(1);
        connection
            .execute(
                "INSERT OR REPLACE INTO generation_jobs VALUES (?1, ?2, ?3)",
                params![job.id, value.to_string(), job.updated_at],
            )
            .unwrap();
        let error = store.generation_jobs().unwrap_err();
        assert_eq!(error.code, "invalid_request");
    }
}
