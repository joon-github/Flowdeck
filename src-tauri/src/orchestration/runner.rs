use super::*;

impl Manager {
    pub(super) async fn drive(
        &self,
        app: &AppHandle,
        initial: &Task,
        mut launch: Launch,
        control: watch::Receiver<Stop>,
    ) -> Result<(), String> {
        let workspace = app.state::<Workspace>();
        let path = workspace.path_env().to_os_string();
        let directory = store::task_dir(&self.directory, &initial.id)?;
        let mut task = initial.clone();

        loop {
            if let Some(status) = stopped_status(*control.borrow()) {
                self.change(app, &task, |entry| {
                    entry.status = status;
                    entry.active_agent = None;
                })?;
                return Ok(());
            }

            let settings = self.settings();
            if !settings.enabled_for(&task.repository_id) {
                return Err("이 프로젝트의 Auto Agent 사용이 중지되었습니다.".into());
            }
            let source = task.attempts.last().map(|attempt| attempt.provider);
            let usage = self.refresh(app, &task.worktree_path, &path, false).await?;
            let candidates = candidates_for_task(&settings, &task, usage);
            let attempted: Vec<_> = task
                .attempts
                .iter()
                .map(|attempt| attempt.provider)
                .collect();
            let requested = launch
                .provider
                .or_else(|| launch.manual.then_some(source).flatten())
                .or_else(|| source.is_none().then_some(task.initial_provider).flatten());
            let visited: Vec<_> = task
                .current_attempts()
                .map(|attempt| attempt.provider)
                .collect();
            let selected = choose(&settings, &candidates, source, &visited, requested);
            if selected.is_none() {
                self.change(app, &task, |entry| {
                    entry.status = TaskStatus::WaitingForQuota;
                    entry.active_agent = None;
                    entry.message = Some(if launch.manual && launch.provider.is_none() && source.is_some() {
                        "이전 Agent를 다시 실행할 수 없습니다. 작업을 이어갈 Agent를 선택하세요."
                    } else {
                        "사용 가능한 Agent가 없습니다. 로그인, 사용량 또는 전환 설정을 확인하세요. 작업 내역은 로컬에 보존했습니다."
                    }.into());
                })?;
                return Ok(());
            }
            let selected = selected.unwrap();
            let provider = selected.provider;
            let authenticated = selected.authenticated == Some(true);
            let last = task.attempts.last();
            let switching = source.is_some_and(|source| provider != source);
            if switching && task.failover_count >= MAX_SWITCHES {
                return Err("이 작업의 전환 횟수 제한에 도달했습니다.".into());
            }
            if let Some(last) = last.filter(|attempt| attempt.handoff_id.is_none()) {
                let transcript = load_transcript(&directory, &last.id);
                let (snapshot, _) = snapshot(&workspace, &task, &path).await?;
                task = self.prepare(app, &task, &directory, &transcript, &snapshot, false)?;
            }
            if task.context_requires_review && !launch.confirm_context {
                self.change(app, &task, |entry| {
                    entry.status = TaskStatus::AwaitingUser;
                    entry.message = Some(
                        "민감정보를 발견했습니다. 마스킹된 인계 기록을 확인한 후 재개하세요."
                            .into(),
                    );
                })?;
                return Ok(());
            }
            let mut registration = Some(workspace.registration.lock().await);
            let repository = workspace.repository(&task.repository_id)?;
            let mut git_operation = Some(repository.operation.lock().await);
            let (git_snapshot, anchor) = snapshot(&workspace, &task, &path).await?;
            if task.needs_worktree_review(&anchor, launch.confirm_worktree) {
                self.change(app, &task, |entry| {
                    entry.status = TaskStatus::AwaitingUser;
                    entry.worktree_review = Some(anchor);
                    entry.message = Some(
                        "브랜치 또는 HEAD가 바뀌었습니다. Git 상태를 확인한 후 재개하세요.".into(),
                    );
                })?;
                return Ok(());
            }
            if source.is_some() && snapshot_sensitive(&git_snapshot) && !launch.confirm_context {
                self.change(app, &task, |entry| {
                    entry.status = TaskStatus::AwaitingUser;
                    entry.context_requires_review = true;
                    entry.message = Some("현재 Git 변경에서 민감정보 패턴을 발견했습니다. Git 상태와 인계 기록을 확인한 후 재개하세요.".into());
                })?;
                return Ok(());
            }
            let program = usage::executable(provider, &task.worktree_path, &path)
                .ok_or("Agent 실행 파일을 찾을 수 없습니다.")?;
            let attempt_id = Uuid::new_v4().to_string();
            let request = store::request_path(&directory, task.turn);
            if !request.is_file() {
                return Err("이 작업의 요구사항 기록을 찾지 못했습니다.".into());
            }
            let session = continuation_session(&task, provider);
            let handoff_prompt = if let Some(previous) = task
                .attempts
                .last()
                .filter(|attempt| session.is_none() || attempt.turn == task.turn)
            {
                let prompt = context::managed_prompt(
                    &task.id,
                    &directory,
                    Some(previous.provider),
                    previous.handoff_id.as_deref(),
                    (task.turn > 0).then_some(request.as_path()),
                );
                let path = directory.join(format!("{attempt_id}.input"));
                store::atomic_write(&path, prompt.as_bytes())?;
                Some(path)
            } else {
                None
            };
            let event_id = attempt_id.clone();
            let event_task = task.clone();
            let event_app = app.clone();
            let approval_app = app.clone();
            let approval_task = task.clone();
            let approval_attempt = attempt_id.clone();
            let transcript_path = directory.join(format!("{attempt_id}.md"));
            let checkpoint = transcript_path.clone();
            let images = images::load(&directory, task.attachment_set)?;
            let run = process::Run {
                provider,
                program: &program,
                root: &task.worktree_path,
                path: &path,
                prompt: handoff_prompt.as_deref().unwrap_or(&request),
                session,
                images: &images,
                model: task.models.get(&provider).map(String::as_str),
            };
            let outcome = run
                .run(
                    control.clone(),
                    |group, dispatch| {
                        let mut inner = self.inner.lock().unwrap();
                        let settings = &inner.journal.settings;
                        if inner.shutting_down
                            || *control.borrow() != Stop::KeepRunning
                            || !inner.jobs.contains_key(&task.id)
                        {
                            return Err("Agent 실행이 취소되었습니다.".into());
                        }
                        if !settings.enabled_for(&task.repository_id)
                            || !settings.enabled_providers.contains(&provider)
                            || attempted
                                .iter()
                                .any(|previous| !settings.allows(*previous, provider))
                            || (!settings.allow_unknown
                                && requested.is_none()
                                && selected.state == UsageState::Unknown)
                            || (switching
                                && launch.provider.is_none()
                                && (settings.mode != Mode::Automatic
                                    || !find(&inner.journal.tasks, &task.repository_id, &task.id)?
                                        .auto_failover_enabled))
                        {
                            return Err(
                                "실행 전 Auto Agent 설정이 바뀌었습니다. 작업을 다시 시작하세요."
                                    .into(),
                            );
                        }
                        let mut next = inner.journal.clone();
                        let entry = find_mut(&mut next.tasks, &task.repository_id, &task.id)?;
                        entry.active_agent = Some(provider);
                        entry.status = TaskStatus::Running;
                        entry.process_group = Some(group);
                        entry.anchor = Some(anchor.clone());
                        entry.worktree_review = None;
                        entry.context_requires_review = false;
                        entry.message = None;
                        entry.failover_count += usize::from(switching);
                        entry.attempts.push(Attempt {
                            id: attempt_id.clone(),
                            turn: task.turn,
                            provider,
                            session_id: session.map(str::to_owned),
                            started_at: timestamp(),
                            ended_at: None,
                            outcome: None,
                            handoff_id: None,
                            usage: None,
                        });
                        bump(entry);
                        let current = entry.clone();
                        store::save(&self.directory, &next)?;
                        inner.journal = next;
                        inner
                            .session_approvals
                            .retain_task_session(&task.id, session.map(|id| (provider, id)));
                        dispatch().map_err(|error| error.to_string())?;
                        drop(inner);
                        drop(git_operation.take());
                        drop(registration.take());
                        emit_task(app, &current);
                        Ok(())
                    },
                    move |session_id, texts, transcript, sensitive, windows, activity, preview| {
                        let manager = event_app.state::<Self>();
                        if let Some(preview) = preview {
                            manager.update_live_preview(&event_task.id, &event_id, preview);
                            return;
                        }
                        if authenticated && !windows.is_empty() {
                            if let Err(error) = manager.cache_windows(&event_app, provider, windows)
                            {
                                tracing::warn!(%error, "agent usage");
                            }
                        }
                        if !texts.is_empty() {
                            if let Err(error) =
                                store::atomic_write(&checkpoint, transcript.as_bytes())
                            {
                                tracing::error!(%error, "auto agent transcript");
                            }
                        }
                        if let Ok(known) = manager.get(&event_task.repository_id, &event_task.id) {
                            if (session_id.is_some()
                                && known
                                    .attempts
                                    .last()
                                    .is_some_and(|attempt| attempt.session_id.is_none()))
                                || (sensitive && !known.context_requires_review)
                            {
                                let _ = manager.change(&event_app, &event_task, |entry| {
                                    entry.context_requires_review |= sensitive;
                                    if let Some(attempt) = entry
                                        .attempts
                                        .last_mut()
                                        .filter(|attempt| attempt.id == event_id)
                                    {
                                        if let Some(id) = session_id {
                                            attempt.session_id = Some(id.into());
                                        }
                                    }
                                });
                            }
                        }
                        if let Some(activity) = activity {
                            manager.observe_chat_activity(&event_task.id, &event_id, activity.phase);
                            let _ = event_app.emit(
                                "task:activity",
                                ActivityEvent {
                                    task_id: &event_task.id,
                                    repository_id: &event_task.repository_id,
                                    attempt_id: &event_id,
                                    activity,
                                },
                            );
                        }
                        for block in texts {
                            manager.emit_output(
                                &event_app,
                                OutputEvent {
                                    task_id: event_task.id.clone(),
                                    repository_id: event_task.repository_id.clone(),
                                    attempt_id: event_id.clone(),
                                    mobile_prompt: false,
                                    block: block.clone(),
                                    attachments: Vec::new(),
                                },
                            );
                        }
                    },
                    Some(Box::new(move |event| {
                        approval_app.state::<Self>().approval_event(
                            &approval_app,
                            &approval_task,
                            &approval_attempt,
                            event,
                        );
                    })),
                )
                .await;
            if provider == Provider::Cursor {
                self.usage_refresh_due.notify_one();
            }
            let unresolved_approval = self.clear_approvals(app, &task);
            if let Some(path) = handoff_prompt {
                let _ = std::fs::remove_file(path);
            }
            let outcome = outcome?;

            let mut observation = outcome.observation;
            observation.approval_required |= outcome.stalled_after_limit || unresolved_approval;
            let mut stop = *control.borrow();
            if stop == Stop::KeepRunning {
                stop = outcome.stopped;
            }
            if observation.transcript.is_empty() {
                observation.transcript = load_transcript(&directory, &attempt_id);
            }
            store::atomic_write(&transcript_path, observation.transcript.as_bytes())?;
            let complete =
                outcome.status.success() && observation.complete && !observation.approval_required;
            let mut limit = (!complete).then(|| observation.limit.take()).flatten();
            if provider == Provider::Codex
                && limit.is_some()
                && stop == Stop::KeepRunning
                && !observation.approval_required
            {
                let fresh = usage::probe(provider, &task.worktree_path, &path).await;
                if fresh.state == UsageState::Exhausted
                    && fresh.account_scope_id == selected.account_scope_id
                {
                    self.cache_limit(app, &fresh)?;
                    limit = Some(fresh);
                }
            }
            if provider == Provider::Claude
                && limit
                    .as_ref()
                    .is_some_and(|status| status.state == UsageState::Exhausted)
            {
                self.cache_limit(app, limit.as_ref().unwrap())?;
            }
            let status = outcome_status(
                outcome.quiescent,
                stop,
                complete,
                observation.approval_required,
                limit.is_some(),
            );
            task = self.change(app, &task, |entry| {
                entry.active_agent = None;
                if outcome.quiescent { entry.process_group = None; }
                entry.status = if complete && status == TaskStatus::Completed { TaskStatus::PreparingContext } else { status };
                entry.message = match status {
                    TaskStatus::Failed if !outcome.quiescent => Some("이전 Agent의 하위 프로세스 종료를 확인할 수 없습니다. 종료된 후 다시 시도하세요.".into()),
                    TaskStatus::Failed => Some(observation.failure.map_or("Agent가 성공 응답 없이 종료했습니다. CLI 로그인, 권한 및 실행 상태를 확인하세요.", usage::Failure::message).into()),
                    TaskStatus::AwaitingUser if outcome.stalled_after_limit => Some("구독 한도 감지 후 Agent가 종료 응답을 보내지 않았습니다. 저장된 작업을 확인한 후 재개하세요.".into()),
                    TaskStatus::AwaitingUser => Some(observation.failure.unwrap_or(usage::Failure::Permission).message().into()),
                    _ => None,
                };
                entry.context_requires_review |= observation.sensitive;
                if let Some(attempt) = entry.attempts.last_mut() {
                    if let Some(session_id) = observation.session_id { attempt.session_id = Some(session_id); }
                    attempt.ended_at = Some(timestamp());
                    attempt.outcome = Some(status);
                    attempt.usage = limit.clone();
                }
            })?;
            if !outcome.quiescent {
                return Ok(());
            }
            if status == TaskStatus::LimitDetected {
                if let Some(usage) = &limit {
                    let _ = app.emit("agent:limit-detected", (&task, usage));
                }
            }
            if let Ok((snapshot, end_anchor)) = snapshot(&workspace, &task, &path).await {
                if status == TaskStatus::Completed && task.anchor.as_ref() != Some(&end_anchor) {
                    task = self.change(app, &task, |entry| entry.anchor = Some(end_anchor))?;
                }
                task = self.prepare(
                    app,
                    &task,
                    &directory,
                    &observation.transcript,
                    &snapshot,
                    true,
                )?;
                let _ = std::fs::remove_file(transcript_path);
            } else if matches!(
                status,
                TaskStatus::LimitDetected | TaskStatus::StoppingAgent
            ) {
                self.change(app, &task, |entry| {
                    entry.status = TaskStatus::AwaitingUser;
                    entry.message = Some(
                        "Git 상태를 확인하지 못했습니다. 작업 폴더를 확인한 후 재개하세요.".into(),
                    );
                })?;
                return Ok(());
            }
            let latest_stop = *control.borrow();
            if let Some(status) = stopped_status(latest_stop) {
                self.change(app, &task, |entry| {
                    entry.status = status;
                    entry.active_agent = None;
                })?;
                return Ok(());
            }
            if let Stop::Switch(target) = latest_stop {
                let inner = self.inner.lock().unwrap();
                if let Some(job) = inner.jobs.get(&task.id) {
                    job.send_if_modified(|current| {
                        if *current != Stop::Switch(target) {
                            return false;
                        }
                        *current = Stop::KeepRunning;
                        true
                    });
                }
                launch = Launch {
                    provider: Some(target),
                    disable_automatic_failover: launch.disable_automatic_failover,
                    ..Launch::default()
                };
                continue;
            }
            if status != TaskStatus::LimitDetected {
                return Ok(());
            }
            task = self.get(&task.repository_id, &task.id)?;
            let settings = self.settings();
            let unavailable = candidates_for_task(&settings, &task, self.status());
            let visited: Vec<_> = task
                .current_attempts()
                .map(|attempt| attempt.provider)
                .collect();
            let next = choose(&settings, &unavailable, Some(provider), &visited, None);
            let verified = limit.as_ref().is_some_and(|usage| {
                usage.state == UsageState::Exhausted && usage.confidence == Confidence::Verified
            });
            let auto = !launch.disable_automatic_failover
                && automatic(&settings, &task, verified, next.is_some());
            if auto {
                task = self.change(app, &task, |entry| {
                    entry.status = TaskStatus::SwitchingAgent;
                    entry.message = next.map(|next| {
                        format!(
                            "{} 사용량 제한으로 {}에 작업을 인계합니다.",
                            provider.label(),
                            next.provider.label()
                        )
                    });
                })?;
                launch = Launch::default();
                continue;
            }
            self.change(app, &task, |entry| {
                entry.status = if next.is_none() && verified { TaskStatus::WaitingForQuota } else { TaskStatus::AwaitingUser };
                entry.message = Some(if entry.context_requires_review {
                    "민감정보를 발견했습니다. 마스킹된 인계 기록을 확인한 후 재개하세요."
                } else if next.is_none() && verified {
                    "사용 가능한 Agent가 없습니다. 작업 내역은 로컬에 보존했습니다."
                } else if settings.mode == Mode::Notify {
                    "사용량 제한이 감지되었습니다. 사용 가능한 Agent는 직접 선택할 수 있습니다."
                } else if verified {
                    "구독 사용량 제한을 확인했습니다. 작업을 이어갈 Agent를 선택하세요."
                } else {
                    "구독 사용량 제한이 의심됩니다. 원인을 확인한 후 재개하거나 다른 Agent를 선택하세요."
                }.into());
            })?;
            return Ok(());
        }
    }

    fn cache_limit(&self, app: &AppHandle, limit: &Usage) -> Result<(), String> {
        self.update(|data| {
            let mut limit = limit.clone();
            if let Some(prior) = data
                .usage
                .iter()
                .find(|usage| usage.provider == limit.provider)
            {
                if limit.windows.is_empty() {
                    limit.windows.clone_from(&prior.windows);
                }
            }
            data.usage.retain(|usage| usage.provider != limit.provider);
            data.usage.push(limit);
            Ok(())
        })?;
        self.emit_usage(app);
        Ok(())
    }

    fn prepare(
        &self,
        app: &AppHandle,
        task: &Task,
        directory: &Path,
        transcript: &str,
        snapshot: &git::HandoffPatches,
        show: bool,
    ) -> Result<Task, String> {
        let last = task.attempts.last().ok_or("인계할 세션이 없습니다.")?;
        let previous = task
            .attempts
            .iter()
            .rev()
            .find_map(|attempt| attempt.handoff_id.clone());
        let request = store::request_path(directory, last.turn);
        let sensitive = snapshot_sensitive(snapshot);
        if show
            && matches!(
                task.status,
                TaskStatus::LimitDetected | TaskStatus::StoppingAgent
            )
        {
            self.change(app, task, |entry| {
                entry.status = TaskStatus::PreparingContext
            })?;
        }
        let id = context::ManagedHandoff {
            task_id: &task.id,
            store: directory,
            root: &task.worktree_path,
            provider: last.provider,
            session_id: last.session_id.as_deref(),
            transcript,
            previous: previous.as_slice(),
            request: (last.turn > 0).then_some(request.as_path()),
            snapshot,
        }
        .write()?;
        self.change(app, task, |entry| {
            if let Some(attempt) = entry.attempts.last_mut() {
                attempt.handoff_id = Some(id);
            }
            entry.context_requires_review |= sensitive;
            entry.status = task.status;
        })
    }
}

pub(super) async fn snapshot(
    workspace: &Workspace,
    task: &Task,
    path: &OsStr,
) -> Result<(git::HandoffPatches, Anchor), String> {
    let repo = workspace.repository(&task.repository_id)?.snapshot();
    let (root, git_dir, _) = git::discover(&task.worktree_path, path).await?;
    if root != task.worktree_path || root != repo.root_path || git_dir != repo.git_dir {
        return Err("등록된 Worktree의 경로 또는 Git 디렉터리가 변경되었습니다.".into());
    }
    let changes = git::handoff_patches(&root, path).await?;
    let anchor = Anchor {
        git_dir,
        branch: changes.branch.clone(),
        head: changes.head.clone(),
    };
    Ok((changes, anchor))
}

pub(super) fn continuation_session(task: &Task, provider: Provider) -> Option<&str> {
    let previous = task.attempts.last()?;
    let previous_turn = previous.turn < task.turn && previous.outcome == Some(TaskStatus::Completed);
    let paused_turn = previous.turn == task.turn && previous.outcome == Some(TaskStatus::Paused);
    if previous.provider != provider || !(previous_turn || paused_turn) {
        return None;
    }
    previous.session_id.as_deref().filter(|id| {
        !id.is_empty()
            && id.len() <= 128
            && id.as_bytes()[0].is_ascii_alphanumeric()
            && id
                .bytes()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'-' | b'_'))
    })
}

fn candidates_for_task(settings: &Settings, task: &Task, usage: Vec<Usage>) -> Vec<Usage> {
    let mut candidates = eligible(task, usage);
    candidates.retain(|candidate| {
        task.attempts
            .iter()
            .all(|attempt| settings.allows(attempt.provider, candidate.provider))
    });
    candidates
}

pub(super) fn eligible(task: &Task, mut usage: Vec<Usage>) -> Vec<Usage> {
    usage.retain(|status| {
        if status.state == UsageState::Unknown && status.authenticated != Some(true) {
            return false;
        }
        let attempts: Vec<_> = task
            .attempts
            .iter()
            .filter(|attempt| attempt.provider == status.provider)
            .collect();
        let exhausted = attempts
            .iter()
            .filter_map(|attempt| attempt.usage.as_ref())
            .any(|prior| {
                prior.state == UsageState::Exhausted
                    && !(status.state == UsageState::Available
                        && status.account_scope_id.is_some()
                        && status.account_scope_id == prior.account_scope_id)
            });
        let cooldown = attempts
            .last()
            .and_then(|attempt| attempt.usage.as_ref())
            .is_some_and(|prior| {
                prior.state == UsageState::TemporarilyLimited
                    && timestamp().saturating_sub(prior.updated_at) < 60_000
            });
        let turn_attempts = task
            .attempts_toward_limit()
            .filter(|attempt| attempt.provider == status.provider)
            .count();
        !exhausted && !cooldown && turn_attempts < 2
    });
    usage
}

pub(super) fn outcome_status(
    quiescent: bool,
    stop: Stop,
    complete: bool,
    approval_required: bool,
    limited: bool,
) -> TaskStatus {
    if !quiescent {
        return TaskStatus::Failed;
    }
    if let Some(status) = stopped_status(stop) {
        return status;
    }
    if matches!(stop, Stop::Switch(_)) {
        return TaskStatus::StoppingAgent;
    }
    if approval_required {
        return TaskStatus::AwaitingUser;
    }
    if complete {
        return TaskStatus::Completed;
    }
    if limited {
        return TaskStatus::LimitDetected;
    }
    TaskStatus::Failed
}

pub(super) fn automatic(
    settings: &Settings,
    task: &Task,
    verified: bool,
    has_candidate: bool,
) -> bool {
    verified
        && has_candidate
        && settings.mode == Mode::Automatic
        && settings.enabled_for(&task.repository_id)
        && task.auto_failover_enabled
        && !task.context_requires_review
        && task.failover_count < MAX_SWITCHES
        && task.attempts_toward_limit().count() < MAX_ATTEMPTS
}

fn snapshot_sensitive(snapshot: &git::HandoffPatches) -> bool {
    [&snapshot.staged, &snapshot.unstaged]
        .into_iter()
        .chain(snapshot.staged_files.iter())
        .chain(snapshot.unstaged_files.iter())
        .chain(snapshot.untracked_files.iter())
        .chain(snapshot.conflict_files.iter())
        .chain(snapshot.branch.iter())
        .any(|text| context::redact(text) != *text)
}

fn load_transcript(directory: &Path, attempt_id: &str) -> String {
    if Uuid::parse_str(attempt_id).is_err() {
        return String::new();
    }
    std::fs::read_to_string(directory.join(format!("{attempt_id}.md"))).unwrap_or_default()
}
