//! A collection's other pages, as Compass has them beside Documents:
//! Aggregations (a pipeline built stage by stage, with its output),
//! Schema (the fields a sample of documents holds, and their types) and
//! Validation (the collection's validator, its level and its action).
use super::bson_view;
use super::collection_view::json_line;
use super::log::{self, Level};
use super::mongo;
use crate::input::Input;
use crate::modal;
use crate::theme::*;
use gpui::{
    AnyElement, Context, Entity, FontWeight, SharedString, Window, div, prelude::*, px, rgb,
};
use mongodb::bson::{Bson, Document, doc};

const ERROR: u32 = 0xE06C75;
const OK: u32 = 0x57C7A4;
/// How many documents a pipeline's output shows.
const PREVIEW: i64 = 20;
/// How many documents Schema reads.
const SAMPLE: i64 = 1000;

fn editor<T: 'static>(text: &str, cx: &mut Context<T>) -> Entity<Input> {
    cx.new(|cx| {
        let mut input = Input::editor(cx);
        input.set_editor_path("stage.js".to_owned());
        input.set_text(text.to_owned(), cx);
        input
    })
}

fn heading(text: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(content(0.5))
        .child(text.into())
}

fn note(text: impl Into<SharedString>, color: gpui::Hsla) -> gpui::Div {
    div()
        .text_size(px(12.))
        .text_color(color)
        .child(text.into())
}

fn code_frame(input: Entity<Input>, height: f32) -> gpui::Div {
    div()
        .h(px(height))
        .rounded_md()
        .border_1()
        .border_color(content(0.1))
        .bg(content(0.03))
        .overflow_hidden()
        .child(input)
}

fn pill(id: SharedString, text: &'static str, on: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(26.))
        .px(px(10.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .text_size(px(12.))
        .cursor_pointer()
        .map(|d| {
            if on {
                d.bg(content(0.1)).text_color(content(1.))
            } else {
                d.text_color(content(0.55)).hover(|s| s.bg(content(0.05)))
            }
        })
        .child(text)
}

fn documents_json(documents: &[Document]) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .p(px(8.))
        .text_size(px(12.))
        .font_family(crate::fonts::mono())
        .children(
            bson_view::shell_text(documents, 1)
                .into_iter()
                .map(|line| json_line(line.into())),
        )
        .into_any_element()
}

// ---- Aggregations ----

struct StageForm {
    operator: Entity<Input>,
    body: Entity<Input>,
    enabled: bool,
}

/// Compass's Aggregations: stages one under the other, each switched on or
/// off, and the pipeline's output up to the stage picked.
pub(crate) struct AggregationsView {
    client: mongodb::Client,
    database: String,
    collection: String,
    stages: Vec<StageForm>,
    /// The output of the stages up to this one (all when `None`).
    upto: Option<usize>,
    output: Option<Result<(Vec<Document>, std::time::Duration), String>>,
    running: bool,
    generation: u64,
}

impl AggregationsView {
    pub(crate) fn new(
        client: mongodb::Client,
        database: String,
        collection: String,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self {
            client,
            database,
            collection,
            stages: Vec::new(),
            upto: None,
            output: None,
            running: false,
            generation: 0,
        };
        view.add_stage("$match", "{}", cx);
        view
    }

    fn add_stage(&mut self, operator: &str, body: &str, cx: &mut Context<Self>) {
        let operator = cx.new(|cx| {
            let mut input = Input::field("Stage", "$match", content(0.35), cx);
            input.set_text(operator.to_owned(), cx);
            input
        });
        let body = editor(body, cx);
        self.stages.push(StageForm {
            operator,
            body,
            enabled: true,
        });
        cx.notify();
    }

    /// The pipeline of the stages switched on, up to `upto`, read from the
    /// shell's syntax.
    fn pipeline(&self, upto: Option<usize>, cx: &gpui::App) -> Result<Vec<Document>, String> {
        let last = upto.unwrap_or(usize::MAX);
        self.stages
            .iter()
            .enumerate()
            .filter(|(index, stage)| *index <= last && stage.enabled)
            .map(|(index, stage)| {
                let operator = stage.operator.read(cx).content.trim().to_owned();
                if !operator.starts_with('$') {
                    return Err(format!(
                        "Stage {}: an operator such as $match or $group.",
                        index + 1
                    ));
                }
                let text = stage.body.read(cx).content.to_string();
                let value =
                    bson_view::parse_value(if text.trim().is_empty() { "{}" } else { &text })
                        .map_err(|e| format!("Stage {} ({operator}): {e}", index + 1))?;
                Ok(doc! { operator: value })
            })
            .collect()
    }

    /// The pipeline as the shell writes it, for the clipboard.
    fn shell_text(&self, cx: &gpui::App) -> Result<String, String> {
        let stages = self.pipeline(None, cx)?;
        let array = Bson::Array(stages.into_iter().map(Bson::Document).collect());
        Ok(format!(
            "db.getCollection('{}').aggregate({})",
            self.collection,
            bson_view::shell_value(&array)
        ))
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        let pipeline = match self.pipeline(self.upto, cx) {
            Ok(pipeline) => pipeline,
            Err(error) => {
                self.output = Some(Err(error));
                cx.notify();
                return;
            }
        };
        // The output is a preview: stages that write run only from the
        // shell line, where the write is plain to see.
        if pipeline
            .iter()
            .any(|stage| stage.contains_key("$out") || stage.contains_key("$merge"))
        {
            self.output = Some(Err(
                "$out and $merge write to a collection; the preview leaves them out. Switch them off, or run the pipeline from Documents' shell line."
                    .into(),
            ));
            cx.notify();
            return;
        }
        self.generation += 1;
        let generation = self.generation;
        self.running = true;
        cx.notify();
        let client = self.client.clone();
        let (database, collection) = (self.database.clone(), self.collection.clone());
        let described = format!(
            "aggregate {database}.{collection} ({} stages)",
            pipeline.len()
        );
        let task = cx.background_executor().spawn(async move {
            mongo::run(
                &client,
                &database,
                &collection,
                mongo::Operation::Aggregate {
                    pipeline,
                    max_time_ms: Some(60_000),
                    skip: 0,
                    limit: PREVIEW,
                },
            )
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.running = false;
                match &result {
                    Ok(_) => log::log(cx, Level::Info, described),
                    Err(error) => log::log(cx, Level::Error, format!("{described}: {error}")),
                }
                this.output = Some(result.map(|page| (page.documents, page.elapsed)));
                cx.notify();
            });
        })
        .detach();
    }

    fn stage_card(&self, index: usize, stage: &StageForm, cx: &mut Context<Self>) -> AnyElement {
        let on = stage.enabled;
        let picked = self.upto == Some(index);
        div()
            .rounded_md()
            .border_1()
            .border_color(if picked {
                picked_accent()
            } else {
                content(0.1)
            })
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(36.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(content(0.07))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(content(0.45))
                            .child(format!("Stage {}", index + 1)),
                    )
                    .child(
                        div()
                            .w(px(140.))
                            .h(px(26.))
                            .px(px(8.))
                            .rounded(px(6.))
                            .bg(content(0.06))
                            .flex()
                            .items_center()
                            .font_family(crate::fonts::mono())
                            .child(stage.operator.clone()),
                    )
                    .child(div().flex_1())
                    .child(
                        pill(
                            SharedString::from(format!("mongster-stage-on-{index}")),
                            if on { "On" } else { "Off" },
                            on,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(stage) = this.stages.get_mut(index) {
                                stage.enabled = !stage.enabled;
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        pill(
                            SharedString::from(format!("mongster-stage-upto-{index}")),
                            "Output here",
                            picked,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.upto = if this.upto == Some(index) {
                                None
                            } else {
                                Some(index)
                            };
                            this.run(cx);
                        })),
                    )
                    .child(
                        pill(
                            SharedString::from(format!("mongster-stage-remove-{index}")),
                            "Remove",
                            false,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if index < this.stages.len() {
                                this.stages.remove(index);
                            }
                            if this.upto.is_some_and(|u| u >= this.stages.len()) {
                                this.upto = None;
                            }
                            cx.notify();
                        })),
                    ),
            )
            .child(
                div()
                    .h(px(110.))
                    .px(px(4.))
                    .when(!on, |d| d.opacity(0.5))
                    .child(stage.body.clone()),
            )
            .into_any_element()
    }
}

impl gpui::Render for AggregationsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stages: Vec<AnyElement> = (0..self.stages.len())
            .map(|index| {
                let stage = &self.stages[index];
                self.stage_card(index, stage, cx)
            })
            .collect();
        let output = match &self.output {
            _ if self.running => note("Running…", content(0.5)).into_any_element(),
            None => note(
                "Run the pipeline to see its first documents here.",
                content(0.45),
            )
            .into_any_element(),
            Some(Err(error)) => note(error.clone(), rgb(ERROR).into()).into_any_element(),
            Some(Ok((documents, _))) if documents.is_empty() => {
                note("The pipeline returns nothing.", content(0.45)).into_any_element()
            }
            Some(Ok((documents, _))) => documents_json(documents),
        };
        let summary = match (&self.output, self.upto) {
            (Some(Ok((documents, elapsed))), upto) => format!(
                "{} documents{}, {} ms",
                documents.len(),
                match upto {
                    Some(stage) => format!(" after stage {}", stage + 1),
                    None => String::new(),
                },
                elapsed.as_millis()
            ),
            _ => String::new(),
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .gap(px(16.))
            .child(
                div()
                    .w(px(520.))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(heading(format!("PIPELINE ({} STAGES)", self.stages.len())))
                            .child(div().flex_1())
                            .child(
                                modal::ghost_button("mongster-agg-copy", "Copy as shell")
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        match this.shell_text(cx) {
                                            Ok(text) => cx.write_to_clipboard(
                                                gpui::ClipboardItem::new_string(text),
                                            ),
                                            Err(error) => this.output = Some(Err(error)),
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                modal::ghost_button("mongster-agg-add", "Add stage")
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.add_stage("$project", "{}", cx)
                                    })),
                            )
                            .child(
                                modal::primary_button("mongster-agg-run", "Run")
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| this.run(cx))),
                            ),
                    )
                    .child(
                        div()
                            .id("mongster-agg-stages")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .children(stages),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(heading(format!("OUTPUT · FIRST {PREVIEW}")))
                            .child(div().flex_1())
                            .child(note(summary, content(0.45))),
                    )
                    .child(
                        div()
                            .id("mongster-agg-output")
                            .flex_1()
                            .min_h_0()
                            .overflow_scroll()
                            .rounded_md()
                            .border_1()
                            .border_color(content(0.08))
                            .bg(content(0.02))
                            .p(px(4.))
                            .child(output),
                    ),
            )
    }
}

// ---- Schema ----

/// A field of the sampled documents: where it is, how many documents have
/// it, the types it takes and how often, and a few of its values.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FieldStats {
    pub path: String,
    pub present: usize,
    pub types: Vec<(&'static str, usize)>,
    pub samples: Vec<String>,
}

/// The fields of `documents`, nested objects opened into dotted paths, in
/// the order they first appear.
pub(crate) fn analyze(documents: &[Document]) -> Vec<FieldStats> {
    fn walk(document: &Document, prefix: &str, out: &mut Vec<FieldStats>, seen: &mut Vec<String>) {
        for (key, value) in document {
            let path = if prefix.is_empty() {
                key.clone()
            } else {
                format!("{prefix}.{key}")
            };
            // Counted once per document, even if repeated.
            if seen.contains(&path) {
                continue;
            }
            seen.push(path.clone());
            let index = match out.iter().position(|f| f.path == path) {
                Some(index) => index,
                None => {
                    out.push(FieldStats {
                        path: path.clone(),
                        present: 0,
                        types: Vec::new(),
                        samples: Vec::new(),
                    });
                    out.len() - 1
                }
            };
            let field = &mut out[index];
            field.present += 1;
            let type_name = bson_view::type_name(value);
            match field.types.iter_mut().find(|(t, _)| *t == type_name) {
                Some((_, n)) => *n += 1,
                None => field.types.push((type_name, 1)),
            }
            if !matches!(value, Bson::Document(_)) && field.samples.len() < 3 {
                let text = bson_view::summary(value, super::settings::Style::Classic);
                if !field.samples.contains(&text) {
                    field.samples.push(text);
                }
            }
            if let Bson::Document(inner) = value {
                walk(inner, &path, out, seen);
            }
        }
    }
    let mut out = Vec::new();
    for document in documents {
        walk(document, "", &mut out, &mut Vec::new());
    }
    for field in &mut out {
        field.types.sort_by_key(|t| std::cmp::Reverse(t.1));
    }
    out
}

/// Compass's Schema: the fields of a sample of the collection.
pub(crate) struct SchemaView {
    client: mongodb::Client,
    database: String,
    collection: String,
    result: Option<Result<(usize, Vec<FieldStats>), String>>,
    running: bool,
}

impl SchemaView {
    pub(crate) fn new(client: mongodb::Client, database: String, collection: String) -> Self {
        Self {
            client,
            database,
            collection,
            result: None,
            running: false,
        }
    }

    fn analyze(&mut self, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        self.running = true;
        cx.notify();
        let client = self.client.clone();
        let (database, collection) = (self.database.clone(), self.collection.clone());
        let task = cx.background_executor().spawn(async move {
            mongo::run(
                &client,
                &database,
                &collection,
                mongo::Operation::Aggregate {
                    pipeline: vec![doc! { "$sample": { "size": SAMPLE } }],
                    max_time_ms: Some(60_000),
                    skip: 0,
                    limit: SAMPLE,
                },
            )
            .map(|page| (page.documents.len(), analyze(&page.documents)))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.running = false;
                this.result = Some(result);
                cx.notify();
            });
        })
        .detach();
    }
}

impl gpui::Render for SchemaView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match &self.result {
            _ if self.running => note("Reading a sample…", content(0.5)).into_any_element(),
            None => note(
                format!("Analyze reads up to {SAMPLE} documents at random and lists their fields, how often each appears and its types."),
                content(0.45),
            )
            .into_any_element(),
            Some(Err(error)) => note(error.clone(), rgb(ERROR).into()).into_any_element(),
            Some(Ok((0, _))) => note("The collection is empty.", content(0.45)).into_any_element(),
            Some(Ok((total, fields))) => {
                let total = *total;
                let cell = |w: f32| div().w(px(w)).flex_shrink_0().px(px(10.)).min_w_0();
                div()
                    .flex()
                    .flex_col()
                    .text_size(px(12.))
                    .child(
                        div()
                            .h(px(30.))
                            .flex()
                            .items_center()
                            .border_b_1()
                            .border_color(content(0.1))
                            .bg(content(0.04))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.7))
                            .child(cell(300.).child("Field"))
                            .child(cell(110.).child("In documents"))
                            .child(cell(260.).child("Types"))
                            .child(div().flex_1().px(px(10.)).child("Values")),
                    )
                    .children(fields.iter().enumerate().map(|(index, field)| {
                        let depth = field.path.matches('.').count();
                        let share = field.present * 100 / total.max(1);
                        let types = field
                            .types
                            .iter()
                            .map(|(t, n)| format!("{t} {}%", n * 100 / field.present.max(1)))
                            .collect::<Vec<_>>()
                            .join(" · ");
                        div()
                            .min_h(px(28.))
                            .flex()
                            .items_center()
                            .border_b_1()
                            .border_color(content(0.04))
                            .when(index % 2 == 1, |d| d.bg(content(0.02)))
                            .child(
                                cell(300.)
                                    .pl(px(10. + depth as f32 * 14.))
                                    .truncate()
                                    .font_family(crate::fonts::mono())
                                    .text_color(content(0.9))
                                    .child(field.path.rsplit('.').next().unwrap_or_default().to_owned()),
                            )
                            .child(
                                cell(110.)
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .w(px(40.))
                                            .h(px(5.))
                                            .rounded_full()
                                            .bg(content(0.08))
                                            .child(
                                                div()
                                                    .h_full()
                                                    .rounded_full()
                                                    .w(px(40. * share as f32 / 100.))
                                                    .bg(if share == 100 {
                                                        rgb(OK).into()
                                                    } else {
                                                        picked_accent()
                                                    }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_color(content(0.6))
                                            .child(format!("{share}%")),
                                    ),
                            )
                            .child(cell(260.).truncate().text_color(content(0.7)).child(types))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .px(px(10.))
                                    .truncate()
                                    .text_color(content(0.5))
                                    .child(field.samples.join(", ")),
                            )
                    }))
                    .into_any_element()
            }
        };
        let summary = match &self.result {
            Some(Ok((total, fields))) if *total > 0 => {
                format!("{} fields in {total} sampled documents", fields.len())
            }
            _ => String::new(),
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(heading("SCHEMA"))
                    .child(note(summary, content(0.45)))
                    .child(div().flex_1())
                    .child(
                        modal::primary_button(
                            "mongster-schema-analyze",
                            if self.result.is_some() {
                                "Analyze again"
                            } else {
                                "Analyze"
                            },
                        )
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| this.analyze(cx))),
                    ),
            )
            .child(
                div()
                    .id("mongster-schema")
                    .flex_1()
                    .min_h_0()
                    .overflow_scroll()
                    .rounded_md()
                    .border_1()
                    .border_color(content(0.08))
                    .bg(content(0.02))
                    .child(body),
            )
    }
}

// ---- Validation ----

/// Compass's Validation: the rules a write must follow, how strictly they
/// apply and what a write that breaks them gets.
pub(crate) struct ValidationView {
    client: mongodb::Client,
    database: String,
    collection: String,
    rules: Entity<Input>,
    level: String,
    action: String,
    loaded: bool,
    status: Option<Result<String, String>>,
    busy: bool,
}

impl ValidationView {
    pub(crate) fn new(
        client: mongodb::Client,
        database: String,
        collection: String,
        cx: &mut Context<Self>,
    ) -> Self {
        let rules = editor("{}", cx);
        let mut view = Self {
            client,
            database,
            collection,
            rules,
            level: "strict".into(),
            action: "error".into(),
            loaded: false,
            status: None,
            busy: false,
        };
        view.load(cx);
        view
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        let client = self.client.clone();
        let (database, collection) = (self.database.clone(), self.collection.clone());
        let task = cx.background_executor().spawn(async move {
            let runtime = mongo::runtime()?;
            runtime.block_on(async {
                let mut cursor = client
                    .database(&database)
                    .list_collections()
                    .filter(doc! { "name": &collection })
                    .await
                    .map_err(|e| e.to_string())?;
                let spec = if cursor.advance().await.map_err(|e| e.to_string())? {
                    Some(cursor.deserialize_current().map_err(|e| e.to_string())?)
                } else {
                    None
                };
                let options = spec.map(|s| s.options).unwrap_or_default();
                Ok::<_, String>((
                    options.validator.unwrap_or_default(),
                    options
                        .validation_level
                        .map(|l| format!("{l:?}").to_lowercase()),
                    options
                        .validation_action
                        .map(|a| format!("{a:?}").to_lowercase()),
                ))
            })
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok((validator, level, action)) => {
                        let text = bson_view::shell_value(&Bson::Document(validator));
                        this.rules.update(cx, |input, cx| input.set_text(text, cx));
                        this.level = level.unwrap_or_else(|| "strict".into());
                        this.action = action.unwrap_or_else(|| "error".into());
                        this.loaded = true;
                        this.status = None;
                    }
                    Err(error) => this.status = Some(Err(error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        let text = self.rules.read(cx).content.to_string();
        let validator =
            match bson_view::parse_object(if text.trim().is_empty() { "{}" } else { &text }) {
                Ok(validator) => validator,
                Err(error) => {
                    self.status = Some(Err(format!("Rules: {error}")));
                    cx.notify();
                    return;
                }
            };
        self.busy = true;
        cx.notify();
        let command = doc! {
            "collMod": &self.collection,
            "validator": validator,
            "validationLevel": &self.level,
            "validationAction": &self.action,
        };
        let client = self.client.clone();
        let database = self.database.clone();
        let described = format!("collMod {}.{} validator", self.database, self.collection);
        let task = cx.background_executor().spawn(async move {
            mongo::runtime()?.block_on(async {
                client
                    .database(&database)
                    .run_command(command)
                    .await
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            })
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match &result {
                    Ok(()) => log::log(cx, Level::Info, described),
                    Err(error) => log::log(cx, Level::Error, format!("{described}: {error}")),
                }
                this.status = Some(result.map(|()| "Saved: new writes follow these rules.".into()));
                cx.notify();
            });
        })
        .detach();
    }
}

impl gpui::Render for ValidationView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let choice = |group: &'static str,
                      values: &'static [(&'static str, &'static str)],
                      current: &str,
                      set: fn(&mut Self, &'static str),
                      cx: &mut Context<Self>| {
            div()
                .flex()
                .items_center()
                .gap(px(2.))
                .children(values.iter().map(|(value, text)| {
                    pill(
                        SharedString::from(format!("mongster-validation-{group}-{value}")),
                        text,
                        current == *value,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        set(this, value);
                        cx.notify();
                    }))
                }))
        };
        let levels = choice(
            "level",
            &[
                ("off", "Off"),
                ("moderate", "Moderate"),
                ("strict", "Strict"),
            ],
            &self.level.clone(),
            |this, v| this.level = v.to_owned(),
            cx,
        );
        let actions = choice(
            "action",
            &[("error", "Error"), ("warn", "Warn")],
            &self.action.clone(),
            |this, v| this.action = v.to_owned(),
            cx,
        );
        let row = |label: &'static str, hint: &'static str, control: AnyElement| {
            div()
                .flex()
                .items_center()
                .gap(px(16.))
                .child(
                    div()
                        .w(px(260.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(content(0.75))
                                .child(label),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(content(0.4))
                                .child(hint),
                        ),
                )
                .child(control)
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(heading("VALIDATION RULES"))
                    .child(div().flex_1())
                    .child(
                        modal::ghost_button("mongster-validation-reload", "Reload")
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| this.load(cx))),
                    )
                    .child(
                        modal::primary_button(
                            "mongster-validation-apply",
                            if self.busy { "Working…" } else { "Apply" },
                        )
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.busy && this.loaded {
                                this.apply(cx)
                            }
                        })),
                    ),
            )
            .child(note(
                "A query in the shell's syntax, often { $jsonSchema: { … } }. {} means no rules.",
                content(0.45),
            ))
            .child(code_frame(self.rules.clone(), 300.))
            .child(row(
                "Level",
                "Strict checks every write; moderate skips documents that already break the rules.",
                levels.into_any_element(),
            ))
            .child(row(
                "Action",
                "Error refuses a write that breaks them; warn writes it and logs a warning.",
                actions.into_any_element(),
            ))
            .when_some(self.status.clone(), |d, status| {
                d.child(match status {
                    Ok(text) => note(text, rgb(OK).into()),
                    Err(error) => note(error, rgb(ERROR).into()),
                })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_counts_fields_types_and_nesting() {
        let documents = vec![
            doc! { "_id": 1, "name": "Ana", "address": { "city": "Lima" } },
            doc! { "_id": 2, "name": 7 },
        ];
        let fields = analyze(&documents);
        let paths: Vec<&str> = fields.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["_id", "name", "address", "address.city"]);
        let name = &fields[1];
        assert_eq!(name.present, 2);
        assert_eq!(name.types.len(), 2);
        assert_eq!(fields[3].present, 1);
    }
}
