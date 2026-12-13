use super::*;
#[test]
fn fixed_library_names_are_manifest_owned_validated_and_unique() {
    let root = std::env::temp_dir().join(format!(
        "library-manifest-{}",
        crate::server::agent_service::uuid_like()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let mut manifest =
        json!({"version":1,"id":"library-test","title":"Library test","library":"ppt"});
    for library in ["io", "host", "process", "tools", "default", "bad-name", ""] {
        manifest["library"] = json!(library);
        std::fs::write(root.join("plugin.json"), manifest.to_string()).unwrap();
        assert!(load(&root).is_err(), "{library}");
    }
    manifest["library"] = json!("ppt");
    std::fs::write(root.join("plugin.json"), manifest.to_string()).unwrap();
    assert_eq!(
        load(&root).unwrap().manifest.library.as_deref(),
        Some("ppt")
    );
    manifest["library"] = json!("blueprint");
    std::fs::write(root.join("plugin.json"), manifest.to_string()).unwrap();
    let (runtime, catalog) = test_runtime();
    let parent = runtime
        .snapshot()
        .into_iter()
        .find(|p| p.id == "skill-packages")
        .unwrap()
        .scope;
    let error = runtime
        .mount(parent, PackagePlugin(load(&root).unwrap()))
        .unwrap_err();
    assert!(
        format!("{error:#}").contains("namespace already belongs"),
        "{error:#}"
    );
    assert_eq!(catalog.packages.catalog()[0]["library"], "blueprint");
    runtime.shutdown().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn plugins_may_omit_skills_but_declared_skills_must_exist_and_be_nonempty() {
    let root = std::env::temp_dir().join(format!(
        "optional-skill-{}",
        crate::server::agent_service::uuid_like()
    ));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("index.html"), "<p>Plugin</p>").unwrap();
    for entry in [None, Some("missing.md"), Some("empty.md")] {
        std::fs::write(root.join("empty.md"), " ").unwrap();
        let mut manifest = json!({"version":1,"id":"optional","title":"Optional page","pages":[{"id":"main","title":"Main","entry":"index.html","renderer":"html"}]});
        if let Some(entry) = entry {
            manifest["skill"] = json!(entry)
        }
        std::fs::write(root.join("plugin.json"), manifest.to_string()).unwrap();
        let result = load(&root);
        if entry.is_some() {
            assert!(result.is_err(), "a declared missing or empty skill must fail");
            continue;
        }
        let mut package = result.unwrap();
        package.scope = Some(42);
        let registry = Registry::default();
        registry
            .entries
            .write()
            .unwrap()
            .insert("optional".into(), package);
        assert_eq!(registry.read("optional").unwrap()["content"], "");
        assert!(registry.page("optional", "main", None).unwrap().is_file());
    }
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn frontmatter_accepts_crlf_and_bom_without_changing_instruction_content() {
    let lf = "---\nname: example\ndescription: Test skill\n---\nFull instructions\n";
    let windows = format!("\u{feff}{}", lf.replace('\n', "\r\n"));
    assert_eq!(frontmatter(lf).unwrap(), frontmatter(&windows).unwrap());
    assert!(windows.ends_with("Full instructions\r\n"));
    assert!(frontmatter("no frontmatter").is_err());
}
#[test]
fn skill_plugin_origin_is_explicit_and_native_contributions_use_the_common_protocol() {
    // Being downloaded inside this repository never makes a package builtin.
    // Under the build-output folder: the host's read-only command sandbox
    // lets tests write there, and nowhere else in the repository.
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!(
            "plugin-protocol-{}",
            crate::server::agent_service::uuid_like()
        ));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("SKILL.md"),
        "---\nname: protocol-test\ndescription: Protocol test\n---\nInstructions.",
    )
    .unwrap();
    let mut manifest = json!({"version":1,"id":"protocol-test","title":"Protocol","skill":"SKILL.md","inject":["plugin:blueprint"],"tools":["arbitrary_native"]});
    std::fs::write(root.join("plugin.json"), manifest.to_string()).unwrap();
    let native = Arc::new(crate::server::plugin_protocol::NativeContributions {
        tools: BTreeMap::from([(
            "arbitrary_native".into(),
            crate::server::plugin_protocol::NativeTool {
                definition: json!({"name":"arbitrary_native","description":"Any registered native contribution","inputSchema":{"type":"object"}}),
                handler: Arc::new(|_, _, args| Box::pin(async move { Ok(args) })),
                permission: ToolPermission::ReadOnly,
            },
        )]),
        frontend_entries: vec![],
        on_unmount: None,
    });
    let builtin = load_builtin(&root, native).unwrap();
    assert!(builtin.origin == Origin::Builtin);
    assert!(
        load(&root).is_err(),
        "external discovery cannot borrow a project-native implementation"
    );
    let (runtime, catalog) = test_runtime();
    let parent = runtime
        .snapshot()
        .into_iter()
        .find(|p| p.id == "skill-packages")
        .unwrap()
        .scope;
    let scope = runtime.mount(parent, PackagePlugin(builtin)).unwrap();
    assert!(catalog.contains("arbitrary_native"));
    assert_eq!(
        catalog
            .packages
            .tools(&std::collections::BTreeSet::from(["protocol-test".into()]))[0]["function"]
            ["name"],
        "arbitrary_native"
    );
    assert!(
        set_enabled(&runtime, &catalog.packages, "blueprint", false, false).is_err(),
        "a live dependency prevents provider unloading"
    );
    runtime.unmount(scope).unwrap();
    assert!(!catalog.contains("arbitrary_native"));
    manifest["tools"] = json!([]);
    std::fs::write(root.join("plugin.json"), manifest.to_string()).unwrap();
    assert!(load(&root).unwrap().origin == Origin::External);
    manifest["origin"] = json!("builtin");
    std::fs::write(root.join("plugin.json"), manifest.to_string()).unwrap();
    assert!(
        load(&root).is_err(),
        "a manifest cannot promote itself to project membership"
    );
    runtime.shutdown().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}
#[tokio::test]
async fn dynamic_command_tools_are_owned_permission_gated_and_cancelled_on_unload() {
    let root = std::env::temp_dir().join(format!(
        "skill-command-{}",
        crate::server::agent_service::uuid_like()
    ));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("SKILL.md"), "---\nname: command-test\ndescription: Test dynamic backend\n---\nRead this before calling the tool.").unwrap();
    std::fs::write(
        root.join("tool.py"),
        r#"import json,sys,time,pathlib
r=json.load(sys.stdin)
if r['params']['arguments'].get('wait'):
    pathlib.Path('started').write_text('started')
    time.sleep(30)
print(json.dumps({'jsonrpc':'2.0','id':r['id'],'result':r['params']}))
"#,
    )
    .unwrap();
    let manifest = json!({"version":1,"id":"command-test","title":"Command test","skill":"SKILL.md","tools":["package_echo"],"command_tools":[{"name":"package_echo","description":"Echo structured arguments","input_schema":{"type":"object","properties":{}},"program":"python3","args":["tool.py"],"timeout_seconds":1}]});
    std::fs::write(root.join("plugin.json"), manifest.to_string()).unwrap();
    let (runtime, catalog) = test_runtime();
    let parent = runtime
        .snapshot()
        .into_iter()
        .find(|p| p.id == "skill-packages")
        .unwrap()
        .scope;
    let scope = runtime
        .mount(parent, PackagePlugin(load(&root).unwrap()))
        .unwrap();
    let active = std::collections::BTreeSet::from(["command-test".to_owned()]);
    let scopes = catalog.packages.scopes(&active);
    assert_eq!(
        catalog.packages.tools(&active)[0]["function"]["name"],
        "package_echo"
    );
    assert!(!catalog.packages.allows(
        "package_echo",
        crate::server::agent_service::PermissionMode::ReadOnly,
        false
    ));
    assert!(!catalog.packages.allows(
        "package_echo",
        crate::server::agent_service::PermissionMode::WorkspaceWrite,
        false
    ));
    assert!(!catalog.packages.allows(
        "package_echo",
        crate::server::agent_service::PermissionMode::FullAccess,
        true
    ));
    let workspace = Arc::new(crate::tools::Workspace::new(&root).unwrap());
    let args = json!({"text":"$(touch should-not-exist); `echo bad`\n原文"});
    let result = catalog
        .execute(workspace.clone(), "package_echo", args.clone())
        .await
        .unwrap();
    assert_eq!(result["arguments"], args);
    assert_eq!(result["workspace_root"], root.to_string_lossy().as_ref());
    assert!(!root.join("should-not-exist").exists());
    // Invalid replacement preserves the original working plugin.
    std::fs::write(root.join("plugin.json"), "{}").unwrap();
    assert!(reload(&runtime, &catalog.packages, "command-test").is_err());
    assert!(catalog.contains("package_echo"));
    std::fs::write(root.join("plugin.json"), manifest.to_string()).unwrap();
    let error = catalog
        .execute(workspace.clone(), "package_echo", json!({"wait":true}))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("timed out"));
    std::fs::remove_file(root.join("started")).unwrap();
    let running = {
        let catalog = catalog.clone();
        tokio::spawn(async move {
            catalog
                .execute(workspace, "package_echo", json!({"wait":true}))
                .await
        })
    };
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while !root.join("started").exists() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    runtime.unmount(scope).unwrap();
    assert!(
        running
            .await
            .unwrap()
            .unwrap_err()
            .to_string()
            .contains("stopped")
    );
    assert!(!catalog.contains("package_echo"));
    assert!(catalog.packages.valid_active(&active, &scopes).is_empty());
    runtime
        .mount(parent, PackagePlugin(load(&root).unwrap()))
        .unwrap();
    assert!(catalog.packages.valid_active(&active, &scopes).is_empty());
    runtime.shutdown().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn package_owns_skill_tools_and_pages_across_unload_and_reload() {
    let (runtime, tools) = test_runtime();
    assert!(tools.contains("blueprint__overview"));
    assert!(tools.packages.owns_tool("blueprint", "blueprint__overview"));
    assert_eq!(tools.packages.skills()[0]["name"], "blueprint");
    let original = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("src/server/builtin_plugins/blueprint/SKILL.md"),
    )
    .unwrap();
    assert_eq!(
        tools.packages.read("blueprint").unwrap()["content"],
        original
    );
    assert!(tools.packages.tools(&Default::default()).is_empty());
    let manifest: Vec<Value> = serde_json::from_str(include_str!("../builtin_plugins/blueprint/tool.json")).unwrap();
    assert_eq!(
        tools
            .packages
            .tools(&std::collections::BTreeSet::from(["blueprint".into()]))
            .len(),
        manifest.len()
    );
    assert!(
        set_enabled(&runtime, &tools.packages, "blueprint", false, false).is_err(),
        "built-in plugins stay active"
    );
    assert!(tools.contains("blueprint__overview"));
    let scope = tools.packages.entries.read().unwrap()["blueprint"].scope.unwrap();
    runtime.unmount(scope).unwrap();
    assert!(!tools.contains("blueprint__overview"));
    assert!(tools.packages.read("blueprint").is_err());
    assert!(tools.packages.skills().as_array().unwrap().is_empty());
    assert_eq!(tools.packages.catalog()[0]["enabled"], false);
    assert!(
        tools
            .packages
            .tools(&std::collections::BTreeSet::from(["blueprint".into()]))
            .is_empty()
    );
    set_enabled(&runtime, &tools.packages, "blueprint", true, false).unwrap();
    assert!(tools.contains("blueprint__overview"));
    runtime.shutdown().unwrap();
    assert!(!tools.contains("blueprint__overview"));
    assert!(tools.packages.skills().as_array().unwrap().is_empty());
}
#[test]
fn local_html_packages_and_resources_obey_ownership_and_path_boundaries() {
    let root =
        std::env::temp_dir().join(format!("skill-page-{}", crate::server::agent_service::uuid_like()));
    std::fs::create_dir_all(root.join("page")).unwrap();
    std::fs::write(
        root.join("SKILL.md"),
        "---\nname: sample\ndescription: Sample skill\n---\nBody.",
    )
    .unwrap();
    std::fs::write(root.join("page/index.html"), "<p>Owned page</p>").unwrap();
    let mut manifest = json!({"version":1,"id":"sample","title":"Sample","skill":"SKILL.md","pages":[{"id":"view","title":"Sample","entry":"page/index.html","renderer":"html"}]});
    std::fs::write(root.join("plugin.json"), manifest.to_string()).unwrap();
    let mut package = load(&root).unwrap();
    package.scope = Some(7);
    let registry = Registry::default();
    registry
        .entries
        .write()
        .unwrap()
        .insert("sample".into(), package);
    assert_eq!(
        std::fs::read_to_string(registry.page("sample", "view", None).unwrap()).unwrap(),
        "<p>Owned page</p>"
    );
    assert!(
        registry
            .page("sample", "view", Some("../SKILL.md"))
            .is_err()
    );
    assert!(registry.page("sample", "unknown", None).is_err());
    registry
        .entries
        .write()
        .unwrap()
        .get_mut("sample")
        .unwrap()
        .scope = None;
    assert!(registry.page("sample", "view", None).is_err());
    manifest["pages"][0]["entry"] = json!("../outside.html");
    std::fs::write(root.join("plugin.json"), manifest.to_string()).unwrap();
    assert!(load(&root).is_err());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn bundled_plugins_discovery_and_local_service_manifest_validation() {
    let root = std::env::temp_dir().join(format!(
        "bundled-plugins-{}",
        crate::server::agent_service::uuid_like()
    ));
    let ppt = root.join("ppt");
    let empty = root.join("not-a-plugin");
    std::fs::create_dir_all(ppt.join("page")).unwrap();
    std::fs::create_dir_all(ppt.join("bin")).unwrap();
    std::fs::create_dir_all(&empty).unwrap();
    std::fs::write(ppt.join("page/index.html"), "<p>PPT</p>").unwrap();
    std::fs::write(ppt.join("bin/helper"), "#!/bin/sh\n").unwrap();
    let manifest = json!({
        "version": 1,
        "id": "ppt",
        "title": "PPT 编辑器",
        "pages": [{"id": "studio", "title": "PPT 编辑器", "entry": "page/index.html", "renderer": "html"}],
        "local_service": {"program": "bin/helper", "args": ["--quiet"]}
    });
    std::fs::write(ppt.join("plugin.json"), manifest.to_string()).unwrap();

    let discovered = discover_bundled_dirs(&root);
    assert_eq!(discovered, vec![ppt.clone()]);

    let loaded = load(&ppt).unwrap();
    assert!(loaded.manifest.enabled_by_default);
    assert_eq!(
        loaded.manifest.local_service.as_ref().unwrap().program,
        "bin/helper"
    );

    let bad_manifest = json!({
        "version": 1,
        "id": "ppt",
        "title": "PPT",
        "local_service": {"program": "bin/missing"}
    });
    std::fs::write(ppt.join("plugin.json"), bad_manifest.to_string()).unwrap();
    assert!(load(&ppt).is_err());

    #[cfg(windows)]
    {
        std::fs::remove_file(ppt.join("bin/helper")).unwrap();
        std::fs::write(ppt.join("bin/helper.exe"), b"MZ").unwrap();
        let win_manifest = json!({
            "version": 1,
            "id": "ppt",
            "title": "PPT",
            "local_service": {"program": "bin/helper"}
        });
        std::fs::write(ppt.join("plugin.json"), win_manifest.to_string()).unwrap();
        let loaded = load(&ppt).unwrap();
        let resolved = resolve_package_executable(
            &ppt,
            &loaded.manifest.local_service.as_ref().unwrap().program,
        )
        .unwrap();
        assert!(resolved.ends_with("helper.exe"));
    }

    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn manifest_prompt_profile_and_inline_skill_body_resolution() {
    let root = std::env::temp_dir().join(format!(
        "manifest-profile-{}",
        crate::server::agent_service::uuid_like()
    ));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("SKILL.md"),
        "---\nname: kg-demo\ndescription: Knowledge graph assistant\n---\n# KG Rules\nAlways cite node IDs.\n",
    )
    .unwrap();
    let manifest = json!({
        "version": 1,
        "id": "kg-demo",
        "library": "kg",
        "title": "KG Demo",
        "skill": "SKILL.md",
        "prompt_profile": "slim",
        "host_libraries": ["attachments", "vision"]
    });
    std::fs::write(root.join("plugin.json"), manifest.to_string()).unwrap();

    let mut loaded = load(&root).unwrap();
    assert_eq!(loaded.manifest.prompt_profile, Some(PromptProfile::Slim));
    assert_eq!(
        loaded.manifest.host_libraries.as_deref(),
        Some(&["attachments".to_owned(), "vision".to_owned()][..])
    );
    loaded.scope = Some(1);

    let registry = Registry::default();
    let settings_path = root.join("skill-packages.json");
    registry.use_test_settings_path(settings_path.clone());
    registry
        .entries
        .write()
        .unwrap()
        .insert("kg-demo".into(), loaded);

    // Manifest declares "slim" -> default resolved profile is Slim; explicit "full" can opt up.
    assert_eq!(registry.resolve_prompt_profile("kg-demo", None), PromptProfile::Slim);
    assert_eq!(
        registry.host_libraries("kg-demo"),
        std::collections::BTreeSet::from(["attachments".to_owned(), "vision".to_owned()])
    );
    assert_eq!(
        registry.resolve_prompt_profile("kg-demo", Some(PromptProfile::Full)),
        PromptProfile::Full
    );
    // Host "slim" lock overrides explicit "full", and host `host_libraries` overrides manifest.
    std::fs::write(
        &settings_path,
        json!({"prompt_profiles":{"kg-demo":"slim"},"host_libraries":{"kg-demo":["vision"]}}).to_string(),
    )
    .unwrap();
    assert_eq!(
        registry.resolve_prompt_profile("kg-demo", Some(PromptProfile::Full)),
        PromptProfile::Slim
    );
    assert_eq!(
        registry.host_libraries("kg-demo"),
        std::collections::BTreeSet::from(["vision".to_owned()])
    );

    // Inline SKILL.md strips frontmatter cleanly and preserves the Markdown body.
    let body = registry.inline_skill_body("kg-demo").unwrap();
    assert!(body.contains("# KG Rules"));
    assert!(body.contains("Always cite node IDs."));
    assert!(!body.contains("description: Knowledge graph assistant"));

    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn iced_native_ui_page_validates_resolves_and_soft_degrades() {
    let root = std::env::temp_dir().join(format!(
        "quickagent-iced-page-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("page")).unwrap();
    std::fs::create_dir_all(root.join("bin")).unwrap();
    std::fs::write(root.join("page/index.html"), "<html>ok</html>").unwrap();
    std::fs::write(
        root.join("SKILL.md"),
        "---\nname: md-native\ndescription: Markdown studio\n---\n# Body\n",
    )
    .unwrap();

    // 1. Path traversal in `renderer: "iced"` must be rejected.
    let bad_manifest = json!({
        "version": 1,
        "id": "md-native",
        "library": "md_native",
        "title": "Markdown",
        "skill": "SKILL.md",
        "pages": [
            { "id": "studio-iced", "title": "Native", "entry": "../escape-bin", "renderer": "iced" }
        ]
    });
    std::fs::write(root.join("plugin.json"), bad_manifest.to_string()).unwrap();
    assert!(load(&root).is_err(), "traversal entry must be rejected");

    // 2. Missing native binary soft-degrades: plugin still loads, catalog reports available=false.
    let good_manifest = json!({
        "version": 1,
        "id": "md-native",
        "library": "md_native",
        "title": "Markdown",
        "skill": "SKILL.md",
        "pages": [
            { "id": "studio", "title": "Web", "entry": "page/index.html", "renderer": "html" },
            { "id": "studio-iced", "title": "Native", "entry": "bin/markdown-iced", "renderer": "iced" }
        ]
    });
    std::fs::write(root.join("plugin.json"), good_manifest.to_string()).unwrap();
    let mut loaded = load(&root).unwrap();
    loaded.scope = Some(7);

    let registry = Registry::default();
    registry
        .entries
        .write()
        .unwrap()
        .insert("md-native".into(), loaded);

    let catalog = registry.catalog();
    let pages = catalog[0]["pages"].as_array().unwrap();
    assert_eq!(pages[0]["renderer"], "html");
    assert_eq!(pages[0]["available"], true);
    assert_eq!(pages[1]["renderer"], "iced");
    assert_eq!(pages[1]["available"], false);
    assert!(registry.native_ui_program("md-native", Some("studio-iced")).is_err());
    assert!(
        registry.page("md-native", "studio-iced", None).is_err(),
        "iced page must not be served over HTTP page asset route"
    );

    // 3. Windows `.exe` fallback resolution (and backslash entry normalization).
    std::fs::write(root.join("bin/markdown-iced.exe"), b"MZ").unwrap();
    let resolved_win =
        resolve_native_ui_entry_inner(&root, r"bin\markdown-iced", true).unwrap();
    assert!(
        resolved_win
            .as_ref()
            .is_some_and(|p| p.file_name().and_then(|n| n.to_str()) == Some("markdown-iced.exe"))
    );

    // 4. Exact native binary resolves and catalog flips available=true.
    std::fs::write(root.join("bin/markdown-iced"), b"#!/bin/sh\n").unwrap();
    let (_, program) = registry
        .native_ui_program("md-native", Some("studio-iced"))
        .unwrap();
    assert_eq!(
        program.file_name().and_then(|n| n.to_str()),
        Some("markdown-iced")
    );
    let catalog2 = registry.catalog();
    assert_eq!(catalog2[0]["pages"][1]["available"], true);

    std::fs::remove_dir_all(root).unwrap();
}
