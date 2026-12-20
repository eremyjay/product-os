use super::{api::PatchworkApi, coordinator::CoordinatorService, git_guide};
use product_os_vcs_client::CoordinatorOperation;
use rmcp::schemars;
use rmcp::schemars::JsonSchema;
use rmcp::{
    handler::server::wrapper::Parameters,
    model::{
        CallToolResult, Implementation, ListResourcesResult, PaginatedRequestParams,
        ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult, Resource,
        ResourceContents, ServerCapabilities, ServerConfig,
    },
    service::RequestContext,
    tool, tool_handler, tool_router, ErrorData as McpError, RoleServer, ServerHandler,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::{Arc, RwLock};
use tokio_util::sync::CancellationToken;

const MAX_TOOL_RESULT_BYTES: usize = 6 * 1024 * 1024;

pub struct PatchworkServer {
    api: PatchworkApi,
    capabilities: Value,
    workloom_context: Arc<RwLock<Value>>,
    coordinator: Option<CoordinatorService>,
    tool_router: rmcp::handler::server::tool::ToolRouter<Self>,
}

impl PatchworkServer {
    pub async fn connect(api: PatchworkApi) -> Result<Self, String> {
        let coordinator = CoordinatorService::from_config(api.config())?;
        let startup_cancel = CancellationToken::new();
        let capabilities = api
            .call("capabilities", vec!["--json".into()], None, &startup_cancel)
            .await;
        if capabilities["ok"] != true {
            return Err(format!(
                "Patchwork API capability discovery failed: {}",
                error_message(&capabilities)
            ));
        }
        let request_versions = capabilities["data"]["first_release_contract"]
            ["agent_api_request_schema_versions"]
            .as_array()
            .ok_or("Patchwork did not report supported API request schema versions")?;
        if !request_versions
            .iter()
            .any(|version| version.as_u64() == Some(1))
        {
            return Err("Patchwork API schema v1 is required by this MCP build".into());
        }

        let status = api
            .call("status", vec!["--json".into()], None, &startup_cancel)
            .await;
        if status["ok"] != true {
            return Err(format!(
                "configured path is not an accessible Patchwork Workloom: {}",
                error_message(&status)
            ));
        }
        // The primary Workloom has no registered name or ID. Its canonical
        // directory identifies it within this MCP instance.
        let workloom_id = status["data"]["workloom_id"].as_str();
        let workloom_name = status["data"]["workloom"].as_str().unwrap_or("primary");
        if workloom_id.is_some_and(str::is_empty) || workloom_name.is_empty() {
            return Err("Patchwork returned an empty Workloom identity".into());
        }

        let workloom_context = json!({
            "schema_version": 1,
            "workloom": workloom_name,
            "workloom_id": workloom_id,
            "path": api.workloom_path(),
            "status": status["data"],
            "source": "Patchwork API v1 status",
        });
        Ok(Self {
            api,
            capabilities: capabilities["data"].clone(),
            workloom_context: Arc::new(RwLock::new(workloom_context)),
            coordinator,
            tool_router: Self::tool_router(),
        })
    }

    fn invoke(
        &self,
        command: &str,
        arguments: Vec<String>,
        context: &RequestContext<RoleServer>,
        idempotent: bool,
    ) -> impl std::future::Future<Output = CallToolResult> + Send + '_ {
        let command = command.to_owned();
        let operation_key = idempotent.then(|| {
            self.api
                .operation_key(&command, &json!(format!("{:?}", context.id)))
        });
        let api = self.api.clone();
        let cancellation = context.ct.clone();
        async move {
            let value = api
                .call(&command, arguments, operation_key.as_deref(), &cancellation)
                .await;
            tool_result(value)
        }
    }

    fn update_workloom_status(&self, status: &Value) {
        if status["ok"] != true {
            return;
        }
        if let Ok(mut context) = self.workloom_context.write() {
            context["status"] = status["data"].clone();
        }
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct EmptyInput {}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct StatusInput {
    /// Optional Workloom-relative path filters.
    #[serde(default)]
    paths: Option<Vec<String>>,
    /// Force file content reads instead of using the status observation cache.
    #[serde(default)]
    fresh: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum DiffView {
    Workloom,
    Included,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DiffInput {
    /// `workloom` compares current files with included content (`git diff` intent); `included` compares the thread with included content (`git diff --cached` intent).
    #[serde(default)]
    view: Option<DiffView>,
    /// Optional Workloom-relative path filters.
    #[serde(default)]
    paths: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct HistoryInput {
    /// Maximum number of revisions to return, from 1 to 100. Defaults to 50.
    #[serde(default)]
    limit: Option<u16>,
    /// Optional Workloom-relative path filters.
    #[serde(default)]
    paths: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PathsInput {
    /// One or more explicit Workloom-relative paths. Maximum 100 paths.
    paths: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RecordInput {
    /// Revision message.
    message: String,
    /// The observed active thread revision ID, or `empty` when the thread has no revision.
    expected_thread_tip: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CoordinatorKeyInput {
    /// Stable unique key for this operation. Reuse only for the identical request.
    idempotency_key: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CoordinatorStageInput {
    /// Explicit repository-relative paths.
    paths: Vec<String>,
    /// Stable unique key for this operation.
    idempotency_key: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CoordinatorCommitInput {
    /// Commit message passed to Git. Git hooks may run.
    message: String,
    /// Stable unique key for this operation.
    idempotency_key: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CoordinatorRecoveryInput {
    /// Stable unique key for this recovery attempt.
    idempotency_key: String,
    /// Exact Git HEAD observed after an interrupted operation, or "unborn".
    accepted_head: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CoordinatorReconcileInput {
    /// Full Git and Patchwork tip IDs from the reviewed remote observations.
    git_tip: String,
    patchwork_tip: String,
    idempotency_key: String,
}

impl PatchworkServer {
    async fn coordinated_inspect(
        &self,
        reconcile: bool,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        let Some(service) = &self.coordinator else {
            return error_result(
                "coordinator_disabled",
                "Start the server with --enable-coordinator.",
            );
        };
        tool_result(service.inspect(reconcile, context.ct).await)
    }

    async fn coordinated_execute(
        &self,
        operation: CoordinatorOperation,
        key: String,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        let Some(service) = &self.coordinator else {
            return error_result(
                "coordinator_disabled",
                "Start the server with --enable-coordinator.",
            );
        };
        tool_result(service.execute(operation, key, context.ct).await)
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct GitMappingInput {
    /// A Git command or concept to explain. This text is never executed.
    git_input: String,
    /// Optional intent to resolve an ambiguous command (for example, receive history or combine histories).
    #[serde(default)]
    intent: Option<String>,
}

#[tool_router]
impl PatchworkServer {
    #[tool(
        name = "vcs.status",
        description = "Inspect Git and Patchwork coordination state for the approved repository.",
        annotations(read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    async fn vcs_status(
        &self,
        Parameters(_): Parameters<EmptyInput>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        self.coordinated_inspect(false, context).await
    }

    #[tool(
        name = "vcs.reconcile_preview",
        description = "Inspect the last remote observations and suggested reconciliation. Makes no changes.",
        annotations(read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    async fn vcs_reconcile_preview(
        &self,
        Parameters(_): Parameters<EmptyInput>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        self.coordinated_inspect(true, context).await
    }

    #[tool(
        name = "vcs.stage",
        description = "Stage explicit paths in Git and project the index into Patchwork. Requires local write permission.",
        annotations(
            read_only_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn vcs_stage(
        &self,
        Parameters(input): Parameters<CoordinatorStageInput>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        self.coordinated_execute(
            CoordinatorOperation::Stage { paths: input.paths },
            input.idempotency_key,
            context,
        )
        .await
    }

    #[tool(
        name = "vcs.commit",
        description = "Commit through Git and project the result into Patchwork. Git hooks may run. Requires local write permission.",
        annotations(read_only_hint = false, idempotent_hint = true, open_world_hint = true)
    )]
    async fn vcs_commit(
        &self,
        Parameters(input): Parameters<CoordinatorCommitInput>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        self.coordinated_execute(
            CoordinatorOperation::Commit {
                message: input.message,
            },
            input.idempotency_key,
            context,
        )
        .await
    }

    #[tool(
        name = "vcs.push",
        description = "Publish to configured destinations. Requires remote write permission.",
        annotations(read_only_hint = false, idempotent_hint = true, open_world_hint = true)
    )]
    async fn vcs_push(
        &self,
        Parameters(input): Parameters<CoordinatorKeyInput>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        self.coordinated_execute(CoordinatorOperation::Push, input.idempotency_key, context)
            .await
    }

    #[tool(
        name = "vcs.fetch",
        description = "Fetch both configured destinations without changing worktree files. Requires local and remote permissions.",
        annotations(read_only_hint = false, idempotent_hint = true, open_world_hint = true)
    )]
    async fn vcs_fetch(
        &self,
        Parameters(input): Parameters<CoordinatorKeyInput>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        self.coordinated_execute(CoordinatorOperation::Fetch, input.idempotency_key, context)
            .await
    }

    #[tool(
        name = "vcs.pull",
        description = "Fetch both destinations and integrate a matching fast-forward. Requires local and remote permissions.",
        annotations(read_only_hint = false, idempotent_hint = true, open_world_hint = true)
    )]
    async fn vcs_pull(
        &self,
        Parameters(input): Parameters<CoordinatorKeyInput>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        self.coordinated_execute(CoordinatorOperation::Pull, input.idempotency_key, context)
            .await
    }

    #[tool(
        name = "patchwork.capabilities",
        description = "Read Patchwork's API and native feature capabilities for the configured Workloom. Git equivalent: no direct Git command; use `git --version` only for Git itself.",
        annotations(
            title = "Patchwork capabilities",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn capabilities(
        &self,
        Parameters(_input): Parameters<EmptyInput>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        self.invoke("capabilities", vec!["--json".into()], &context, false)
            .await
    }

    #[tool(
        name = "patchwork.status",
        description = "Inspect the configured Workloom's native Patchwork state: active thread, revision tips, included changes, Workloom edits, and unrecorded paths. Git equivalent: `git status`.",
        annotations(
            title = "Patchwork status",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn status(
        &self,
        Parameters(input): Parameters<StatusInput>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        let mut arguments = vec!["--json".into()];
        if input.fresh.unwrap_or(false) {
            arguments.push("--fresh".into());
        }
        match path_arguments(input.paths) {
            Ok(paths) => {
                arguments.extend(paths.into_iter().flat_map(|path| ["--path".into(), path]))
            }
            Err(error) => return error_result("invalid_path", error),
        }
        let result = self.invoke("status", arguments, &context, false).await;
        if let Some(value) = result.structured_content.as_ref() {
            self.update_workloom_status(value);
        }
        result
    }

    #[tool(
        name = "patchwork.diff",
        description = "Inspect a bounded Patchwork diff. `workloom` view is the closest `git diff` intent; `included` view is the closest `git diff --cached` or `--staged` intent. Patchwork does not have Git's index.",
        annotations(
            title = "Patchwork diff",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn diff(
        &self,
        Parameters(input): Parameters<DiffInput>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        let mut arguments = vec!["--json".into()];
        if matches!(input.view, Some(DiffView::Included)) {
            arguments.push("--pending".into());
        }
        match path_arguments(input.paths) {
            Ok(paths) => {
                arguments.extend(paths.into_iter().flat_map(|path| ["--path".into(), path]))
            }
            Err(error) => return error_result("invalid_path", error),
        }
        self.invoke("diff", arguments, &context, false).await
    }

    #[tool(
        name = "patchwork.history",
        description = "Read bounded Patchwork revision history. Git equivalent: `git log`; use revision IDs and Patchwork terminology in follow-up actions.",
        annotations(
            title = "Patchwork history",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn history(
        &self,
        Parameters(input): Parameters<HistoryInput>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        let limit = input.limit.unwrap_or(50);
        if !(1..=100).contains(&limit) {
            return error_result("invalid_limit", "history limit must be between 1 and 100");
        }
        let mut arguments = vec![
            "--summary".into(),
            "--json".into(),
            "--limit".into(),
            limit.to_string(),
        ];
        match path_arguments(input.paths) {
            Ok(paths) => {
                arguments.extend(paths.into_iter().flat_map(|path| ["--path".into(), path]))
            }
            Err(error) => return error_result("invalid_path", error),
        }
        self.invoke("history", arguments, &context, false).await
    }

    #[tool(
        name = "patchwork.threads",
        description = "List threads visible from the configured Workloom. A Patchwork thread is a named line through its history graph. Git equivalent: `git branch --list`.",
        annotations(
            title = "Patchwork threads",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn threads(
        &self,
        Parameters(_input): Parameters<EmptyInput>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        self.invoke(
            "thread",
            vec!["list".into(), "--json".into()],
            &context,
            false,
        )
        .await
    }

    #[tool(
        name = "vcs.recover",
        description = "Recover an interrupted local operation without repeating the Git write. Requires local and recovery permissions.",
        annotations(
            read_only_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn vcs_recover(
        &self,
        Parameters(input): Parameters<CoordinatorRecoveryInput>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        self.coordinated_execute(
            CoordinatorOperation::Recover {
                accepted_head: input.accepted_head,
            },
            input.idempotency_key,
            context,
        )
        .await
    }

    #[tool(
        name = "vcs.retry",
        description = "Inspect destinations and resume a pending remote operation. Requires local, remote and recovery permissions.",
        annotations(read_only_hint = false, idempotent_hint = true, open_world_hint = true)
    )]
    async fn vcs_retry(
        &self,
        Parameters(input): Parameters<CoordinatorRecoveryInput>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        self.coordinated_execute(
            CoordinatorOperation::Retry {
                accepted_head: input.accepted_head,
            },
            input.idempotency_key,
            context,
        )
        .await
    }

    #[tool(
        name = "vcs.reconcile_apply",
        description = "Integrate matching remote histories at explicitly reviewed tips. Requires local, remote and recovery permissions.",
        annotations(read_only_hint = false, idempotent_hint = true, open_world_hint = true)
    )]
    async fn vcs_reconcile_apply(
        &self,
        Parameters(input): Parameters<CoordinatorReconcileInput>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        self.coordinated_execute(
            CoordinatorOperation::Reconcile {
                git_tip: input.git_tip,
                patchwork_tip: input.patchwork_tip,
            },
            input.idempotency_key,
            context,
        )
        .await
    }

    #[tool(
        name = "patchwork.worklooms",
        description = "Show this MCP instance's single configured Workloom context. A Workloom is an isolated task environment; Git worktree is only an analogy.",
        annotations(
            title = "Configured Workloom",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn worklooms(
        &self,
        Parameters(_input): Parameters<EmptyInput>,
        _context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        let context = self
            .workloom_context
            .read()
            .map(|value| value.clone())
            .unwrap_or_else(|_| json!({"error":{"code":"context_unavailable"}}));
        let workloom = json!({
            "id": context["workloom_id"],
            "name": context["workloom"],
            "path": context["path"],
            "active_thread": context["status"]["thread"],
            "thread_revision": context["status"]["thread_revision"],
            "loom_revision": context["status"]["loom_revision"],
        });
        tool_result(json!({"ok":true,"worklooms":[workloom],"scope":"configured Workloom only"}))
    }

    #[tool(
        name = "patchwork.verify",
        description = "Run Patchwork's full swatch-integrity verification on the configured repository. This can take longer than status or diff. There is no exact Git equivalent.",
        annotations(
            title = "Verify Patchwork integrity",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn verify(
        &self,
        Parameters(_input): Parameters<EmptyInput>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        self.invoke("verify", vec![], &context, false).await
    }

    #[tool(
        name = "patchwork.include",
        description = "Include explicit Workloom-relative paths in the next Patchwork record. Git equivalent: `git add <paths>`. Inspect status first; only the supplied paths are included.",
        annotations(
            title = "Include Patchwork paths",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn include(
        &self,
        Parameters(input): Parameters<PathsInput>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        let paths = match validate_mutation_paths(input.paths) {
            Ok(paths) => paths,
            Err(error) => return error_result("invalid_path", error),
        };
        self.invoke("include", paths, &context, true).await
    }

    #[tool(
        name = "patchwork.exclude",
        description = "Remove explicit paths from pending Patchwork changes while preserving current Workloom files. Git equivalent: `git restore --staged <paths>` or `git reset HEAD -- <paths>`.",
        annotations(
            title = "Exclude Patchwork paths",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn exclude(
        &self,
        Parameters(input): Parameters<PathsInput>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        let paths = match validate_mutation_paths(input.paths) {
            Ok(paths) => paths,
            Err(error) => return error_result("invalid_path", error),
        };
        self.invoke("exclude", paths, &context, true).await
    }

    #[tool(
        name = "patchwork.record",
        description = "Record the included changes as a Patchwork revision on the active thread. Git equivalent: `git commit -m`, but this creates a Patchwork revision, not a Git commit object. First inspect status and pass its observed thread revision as expected_thread_tip; use `empty` for an unborn thread. Configured trusted blocking stitch checks may run as part of recording.",
        annotations(
            title = "Record Patchwork revision",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn record(
        &self,
        Parameters(input): Parameters<RecordInput>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        if input.message.trim().is_empty()
            || input.message.len() > 4096
            || input.message.contains('\0')
        {
            return error_result(
                "invalid_message",
                "message must contain 1 to 4096 bytes and no NUL bytes",
            );
        }
        if input.expected_thread_tip != "empty"
            && !(input.expected_thread_tip.len() == 64
                && input
                    .expected_thread_tip
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit()))
        {
            return error_result(
                "invalid_thread_tip",
                "expected_thread_tip must be a 64-character revision ID or `empty`",
            );
        }
        self.invoke(
            "record",
            vec![
                "-m".into(),
                input.message,
                "--expect-thread-tip".into(),
                input.expected_thread_tip,
            ],
            &context,
            true,
        )
        .await
    }

    #[tool(
        name = "patchwork.explain_git_mapping",
        description = "Explain how one Git command or concept maps to Patchwork. Classifies exact shim support, workflow analogies, partial mappings, ambiguity, and unsupported forms. This tool only explains the supplied text and never executes it.",
        annotations(
            title = "Explain Git equivalent",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn explain_git_mapping(
        &self,
        Parameters(input): Parameters<GitMappingInput>,
        _context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        let git_input = input.git_input.trim();
        if git_input.is_empty() || git_input.len() > 512 || git_input.contains('\0') {
            return error_result(
                "invalid_git_input",
                "git_input must contain 1 to 512 bytes and no NUL bytes",
            );
        }
        if input
            .intent
            .as_ref()
            .is_some_and(|intent| intent.len() > 512 || intent.contains('\0'))
        {
            return error_result(
                "invalid_intent",
                "intent must contain at most 512 bytes and no NUL bytes",
            );
        }
        tool_result(serde_json::to_value(git_guide::explain(git_input, input.intent.as_deref())).unwrap_or_else(|_| {
            json!({"mapping_kind":"unsupported","git_input":git_input,"patchwork_terms":[],"native_cli":null,"mcp_tools":[],"caveats":["The mapping could not be serialized."],"source":"Patchwork Git mapping catalog"})
        }))
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for PatchworkServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .build(),
        )
        .with_server_info(Implementation::from_build_env())
        .with_instructions(
            "Use Patchwork's native names: Workloom, thread, revision, record, include, exclude, and weave. Start by inspecting patchwork.status or patchwork.diff. Before recording, use the observed thread_revision as expected_thread_tip. Use patchwork.explain_git_mapping to translate Git wording; the helper is descriptive only and never executes Git text. Mutations require the configured Patchwork API grant when capability enforcement is enabled.",
        )
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, McpError> {
        Ok(ListResourcesResult::with_all_items(vec![
            Resource::new("patchwork://capabilities", "patchwork-capabilities")
                .with_title("Patchwork capabilities")
                .with_description("Live Patchwork feature and API capability discovery for this configured Workloom")
                .with_mime_type("application/json"),
            Resource::new("patchwork://workloom/context", "workloom-context")
                .with_title("Configured Workloom context")
                .with_description("Current Workloom binding and latest observed Patchwork status")
                .with_mime_type("application/json"),
            Resource::new("patchwork://guide/native-concepts", "patchwork-native-concepts")
                .with_title("Patchwork native concepts")
                .with_description("Canonical Patchwork vocabulary for agent workflows")
                .with_mime_type("application/json"),
            Resource::new("patchwork://guide/git-equivalents", "patchwork-git-equivalents")
                .with_title("Git equivalents in Patchwork")
                .with_description("Curated comparison that distinguishes exact shim forms from workflow analogies")
                .with_mime_type("application/json"),
        ]))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, McpError> {
        let uri = request.uri;
        let value = match uri.as_str() {
            "patchwork://capabilities" => self.capabilities.clone(),
            "patchwork://workloom/context" => self
                .workloom_context
                .read()
                .map(|value| value.clone())
                .unwrap_or_else(|_| json!({"error":{"code":"context_unavailable"}})),
            "patchwork://guide/native-concepts" => native_concepts_guide(),
            "patchwork://guide/git-equivalents" => git_guide::guide_document(),
            _ => {
                return Err(McpError::invalid_params(
                    format!("unknown Patchwork resource: {uri}"),
                    None,
                ));
            }
        };
        let text = serde_json::to_string_pretty(&value)
            .map_err(|error| McpError::internal_error(error.to_string(), None))?;
        Ok(ReadResourceResult::new(vec![ResourceContents::text(text, &uri)]).into())
    }
}

fn native_concepts_guide() -> Value {
    json!({
        "schema_version": 1,
        "terms": [
            {"term":"Workloom","meaning":"An isolated task environment containing files and task context."},
            {"term":"thread","meaning":"A named line through the Patchwork history graph."},
            {"term":"revision","meaning":"An immutable history entry created by record."},
            {"term":"record","meaning":"Create a revision from included Workloom changes."},
            {"term":"include","meaning":"Select Workloom-relative paths for the next record."},
            {"term":"exclude","meaning":"Remove selected paths from pending changes while preserving Workloom files."},
            {"term":"weave","meaning":"Combine compatible histories after preview and expected-state validation."},
            {"term":"loom mark","meaning":"Save a recoverable Workloom state."},
            {"term":"trial loom","meaning":"Explore an alternative in an isolated Workloom before promotion."},
            {"term":"swatch","meaning":"Immutable content stored by Patchwork."},
            {"term":"pattern","meaning":"A path-to-swatch snapshot."},
            {"term":"seam","meaning":"Durable, recoverable history of a Patchwork mutation."}
        ],
        "workflow": [
            "Inspect with patchwork.status and patchwork.diff.",
            "Use patchwork.include or patchwork.exclude with explicit paths.",
            "Inspect status again, then record with the observed thread_revision as expected_thread_tip.",
            "If a mutation reports an uncertain outcome, inspect status and seam history before retrying."
        ]
    })
}

fn path_arguments(paths: Option<Vec<String>>) -> Result<Vec<String>, String> {
    let Some(paths) = paths else {
        return Ok(Vec::new());
    };
    validate_paths(paths, 100)
}

fn validate_mutation_paths(paths: Vec<String>) -> Result<Vec<String>, String> {
    validate_paths(paths, 100)
}

fn validate_paths(paths: Vec<String>, max_paths: usize) -> Result<Vec<String>, String> {
    if paths.is_empty() || paths.len() > max_paths {
        return Err(format!("supply between 1 and {max_paths} paths"));
    }
    let mut total_bytes = 0usize;
    let mut validated = Vec::with_capacity(paths.len());
    for path in paths {
        if path.is_empty() || path.len() > 1024 || path.contains('\0') {
            return Err("each path must contain 1 to 1024 bytes and no NUL bytes".into());
        }
        if path.starts_with('/') || path.starts_with('\\') || path.starts_with('-') {
            return Err(format!(
                "path must be relative and cannot look like an option: {path:?}"
            ));
        }
        let components = path.split(['/', '\\']).collect::<Vec<_>>();
        if components
            .iter()
            .any(|component| component.is_empty() || *component == "." || *component == "..")
        {
            return Err(format!(
                "path must not contain empty, `.` or `..` components: {path:?}"
            ));
        }
        total_bytes = total_bytes.saturating_add(path.len());
        if total_bytes > 16 * 1024 {
            return Err("combined path input cannot exceed 16384 bytes".into());
        }
        validated.push(path);
    }
    Ok(validated)
}

fn tool_result(mut value: Value) -> CallToolResult {
    let serialized_size = serde_json::to_vec(&value).map_or(0, |bytes| bytes.len());
    if serialized_size > MAX_TOOL_RESULT_BYTES {
        let operation_key = value.get("operation_key").cloned().unwrap_or(Value::Null);
        value = json!({
            "ok": false,
            "error": {
                "code": "tool_result_too_large",
                "message": "Patchwork returned more data than this MCP tool can expose. Narrow the path filter or reduce the history limit.",
                "recovery_hint": "Retry with a smaller query; do not replay a mutation just because the response was too large."
            },
            "operation_key": operation_key
        });
    }
    if value["ok"] == false {
        CallToolResult::structured_error(value)
    } else {
        CallToolResult::structured(value)
    }
}

fn error_result(code: &str, message: impl Into<String>) -> CallToolResult {
    CallToolResult::structured_error(json!({
        "ok": false,
        "error": {"code": code, "message": message.into()}
    }))
}

fn error_message(response: &Value) -> String {
    response
        .pointer("/error/message")
        .and_then(Value::as_str)
        .or_else(|| response.pointer("/error/code").and_then(Value::as_str))
        .unwrap_or("unknown Patchwork API error")
        .to_owned()
}
