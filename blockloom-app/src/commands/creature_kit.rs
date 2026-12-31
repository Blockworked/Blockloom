//! Review and adopt one immutable family snapshot. Projects stay independent.
use super::{close_open_project, emit, lock, owner_lock, reindex, review, sync_ide};
use crate::{
    AppHandle,
    state::{AppState, OpenProject, SharedState},
};
use blockloom_core::{
    creature_kit::{
        Rig,
        appearance::Edition,
        family::{self, Family},
        history::{self, Base},
        surface::{self, Book, SheetSlot, Surface, Template},
    },
    library,
    pack::GamePack,
    project, sync,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tempfile::TempDir;

pub(crate) struct Review {
    id: String,
    source: Option<(PathBuf, Base)>,
    original: Edit,
    looks: Option<Book>,
    template: Option<Template>,
    hints: Vec<Value>,
    ready: Option<Preview>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
enum Edit {
    Graph(Family),
    Surfaces(Book),
}

struct Preview {
    family: Edit,
    cost: Value,
    draft: TempDir,
    token: String,
    destination: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Request {
    expected_project: Option<String>,
    review: Option<String>,
    family: Option<Edit>,
    #[serde(default)]
    surfaces: bool,
    template: Option<Template>,
    token: Option<String>,
}

fn stale() -> String {
    "Family review expired: reopen Creature kit and review the current project".into()
}

fn current(s: &AppState) -> Result<Option<&Path>, String> {
    if s.running || s.paused || s.interface_edit.is_some() || !s.invalid_field_buffers.is_empty() {
        return Err("Project busy: stop Play and finish your edits".into());
    }
    if let Some(open) = &s.open {
        review::check_copy_source(s, open)?;
    }
    Ok(s.project_dir())
}

fn read_rig(dir: &Path) -> Result<Rig, String> {
    serde_json::from_slice(&fs::read(dir.join("rig.json")).map_err(|e| e.to_string())?)
        .map_err(|e| format!("Invalid rig ({e}): restore a single binding manifest"))
}

fn read_family(dir: &Path) -> Result<Family, String> {
    serde_json::from_slice(&fs::read(dir.join("recipe.json")).map_err(|e|e.to_string())?)
        .map_err(|e|format!("Incompatible family ({e}): keep playing this project or start a new family in Projects"))
}

/// A single part saved before sheets becomes a sheet of one.
fn sheet_of(mut book: Book, dir: &Path, game: &project::Project, rig: &Rig) -> Book {
    if rig.motion == "template.v1" && book.sheet.is_none() {
        let start = fs::read(dir.join("recipe.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Template>(&b).ok());
        let title = start.map_or_else(|| game.name.clone(), |t| t.name);
        let named = book.parts.keys().filter_map(|key| {
            let function = rig.roles.get(key)?.function;
            let name = title.trim().chars().take(40).collect::<String>();
            let name = name.trim().to_owned();
            Some((key.clone(), SheetSlot { name, function }))
        });
        book.sheet = Some(named.collect());
    }
    book
}

fn check_files(dir: &Path, game: &project::Project, rig: &Rig) -> Result<Option<Book>, String> {
    let graph = rig.motion == "socket-slides.v1";
    if dir.join("surfaces.json").is_file() {
        let book = surface::load(dir)?;
        surface::verify(dir, game, rig, &book)?;
        if graph {
            book.review_family(&read_family(dir)?, game, rig)?;
        }
        return Ok(Some(book));
    }
    if graph {
        family::review_project(&read_family(dir)?, game, rig)?;
    } else {
        rig.verify(game, &[])?;
    }
    Ok(None)
}

fn suggestions(game: &project::Project, rig: &Rig, book: &Book) -> Vec<Value> {
    use blockloom_core::{creature_kit::Function, scene::Visual};
    let mut hints = vec![];
    let occupied = book.keys();
    for (key, binding) in &rig.roles {
        if occupied.contains(key) || matches!(binding.function, Function::Mark | Function::Cargo) {
            continue;
        }
        let Some(a) = game.actor(&binding.actor) else {
            continue;
        };
        let color = |s: &str| {
            u32::from_str_radix(s.trim_start_matches('#'), 16)
                .map(|v| [(v >> 16) as u8, (v >> 8) as u8, v as u8])
                .unwrap_or([108, 128, 144])
        };
        let graph = rig.motion == "socket-slides.v1";
        let face = match a.visual() {
            Some(Visual::Rect { size, color: ink })
                if graph && binding.function != Function::Eye =>
            {
                Surface::panel(*size, color(ink))
            }
            Some(Visual::Rect { size, color: ink }) if !graph => {
                Surface::plain([size[0], size[1], 1.], color(ink))
            }
            Some(Visual::Cuboid { size, color: ink }) => {
                Surface::plain(size.map(|x| 100. * x), color(ink))
            }
            Some(Visual::Circle { radius, color: ink }) => {
                Surface::plain([2. * radius; 3], color(ink))
            }
            Some(Visual::Sphere { radius, color: ink }) => {
                Surface::plain([200. * radius; 3], color(ink))
            }
            _ => continue,
        };
        hints.push(json!({"role":key,"name":a.name,"face":face}));
    }
    hints
}

impl Review {
    fn load(
        s: &AppState,
        expected: Option<String>,
        surfaces: bool,
        template: Option<Template>,
    ) -> Result<Self, String> {
        let dir = current(s)?;
        if expected
            .is_some_and(|wanted| dir.map(Path::to_string_lossy).unwrap_or_default() != wanted)
        {
            return Err(stale());
        }
        let mut hints = vec![];
        let mut looks = None;
        let (source, original) = if let Some(start) = &template {
            if dir.is_some() {
                return Err("Project open: start a separate part from Projects".into());
            }
            (None, Edit::Surfaces(start.begin()?))
        } else if let Some(dir) = dir {
            let recipe = dir.join("recipe.json");
            if !recipe.is_file() {
                return Err(
                    "No creature recipe here: choose Creature kit in Projects to start a family"
                        .into(),
                );
            }
            let base = Base::read(&recipe).map_err(|e| e.to_string())?;
            let game = project::read_project_dir(dir)?;
            let rig = read_rig(dir)?;
            looks = check_files(dir, &game, &rig)?;
            let doc = if surfaces || rig.motion != "socket-slides.v1" {
                let book = looks.clone().unwrap_or_else(|| Book::blank(&rig));
                let book = sheet_of(book, dir, &game, &rig);
                hints = suggestions(&game, &rig, &book);
                Edit::Surfaces(book)
            } else {
                Edit::Graph(read_family(dir)?)
            };
            base.check().map_err(|e| e.to_string())?;
            (Some((dir.to_owned(), base)), doc)
        } else {
            if surfaces {
                return Err("No project: open a saved creature to edit its surfaces".into());
            }
            (None, Edit::Graph(Family::blank()))
        };
        Ok(Self {
            id: sync::new_session(),
            source,
            original,
            template,
            looks,
            hints,
            ready: None,
        })
    }

    fn check(&self, s: &AppState) -> Result<(), String> {
        if current(s)? != self.source.as_ref().map(|(path, _)| path.as_path()) {
            return Err(stale());
        }
        if let Some((_, base)) = &self.source {
            base.check().map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn preview(&self, family: Edit) -> Result<Preview, String> {
        let draft = tempfile::tempdir().map_err(|e| e.to_string())?;
        let path = draft.path();
        let (game, rig, recipe, looks) = match (&self.original, &family) {
            (Edit::Graph(base), Edit::Graph(f)) => {
                if f.key != base.key
                    || f.next < base.next
                    || f.parts.iter().any(|p| {
                        p.id < base.next && base.part(p.id).is_none_or(|old| old.role != p.role)
                    })
                {
                    return Err(
                        "Family identity changed: keep the original part IDs and roles".into(),
                    );
                }
                let (game, rig) = family::build(f)?;
                (
                    game,
                    rig,
                    serde_json::to_vec_pretty(f).map_err(|e| e.to_string())?,
                    self.looks.as_ref(),
                )
            }
            (Edit::Surfaces(base), Edit::Surfaces(book)) => {
                if book.family != base.family
                    || book.profile != base.profile
                    || book.seams != base.seams
                    || book.contacts != base.contacts
                    || book.obstacles != base.obstacles
                    || book.parts.is_empty()
                    || book.sheet.is_some() != base.sheet.is_some()
                    || (book.sheet.is_none() && !base.keys().is_subset(&book.keys()))
                {
                    return Err("Missing surfaces or clearance constraints: keep the current roles and joint pins".into());
                }
                if let Some(start) = &self.template {
                    let (game, rig) = book.lay_out(&start.name, None)?;
                    (
                        game,
                        rig,
                        serde_json::to_vec_pretty(start).map_err(|e| e.to_string())?,
                        Some(book),
                    )
                } else {
                    let (dir, _) = self.source.as_ref().ok_or_else(stale)?;
                    let mut game = project::read_project_dir(dir)?;
                    let mut rig = read_rig(dir)?;
                    if book.sheet.is_some() {
                        let title = game.name.clone();
                        (game, rig) = book.lay_out(&title, Some((game, rig, base)))?;
                    }
                    game.id = sync::new_session();
                    (
                        game,
                        rig,
                        fs::read(dir.join("recipe.json")).map_err(|e| e.to_string())?,
                        Some(book),
                    )
                }
            }
            _ => return Err(stale()),
        };
        if let Some((source, _)) = &self.source {
            history::copy_assets(source, path).map_err(|e| e.to_string())?;
            history::check_slots(path, &rig)?;
        }
        let earlier = Edition::current(path).ok();
        fs::write(path.join("recipe.json"), recipe).map_err(|e| e.to_string())?;
        let (game, cost) = if let Some(book) = looks {
            let output = book.bake(&game, &rig)?;
            output.write(book, path)?;
            check_files(path, &output.project, &rig)?;
            let mut cost = json!(output.metrics);
            cost["kit"] = json!(output.edition.key());
            for path in book.parts.keys() {
                cost["parts"][path] = json!(rig.reference(path)?);
                cost["sizes"][path] = json!(output.edition.size_mm(path));
            }
            if let Some(earlier) = &earlier {
                cost["lost"] = json!(output.edition.lost_since(earlier));
            }
            (output.project, cost)
        } else {
            (game, Value::Null)
        };
        let destination = project::unused_project_dir(&project::default_projects_dir(), &game.name);
        GamePack::new(game).write(&path.join("game.pack"))?;
        let base = self.source.as_ref().map(|(_, b)| b.clone());
        let token = history::freeze(
            path,
            base,
            &serde_json::to_string_pretty(&rig).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        Ok(Preview {
            family,
            draft,
            token,
            destination,
            cost,
        })
    }
}

impl Preview {
    fn publish(self, r: &Review, s: &mut AppState, app: &AppHandle) -> Result<Value, String> {
        let dir = self.destination;
        let parent = dir.parent().ok_or_else(stale)?;
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let stage = tempfile::tempdir_in(parent).map_err(|e| e.to_string())?;
        let frozen = history::stage(self.draft.path(), &self.token, &stage.path().join("copy"))
            .map_err(|e| e.to_string())?;
        let actual = project::read_project_dir(&frozen)?;
        let rig: Rig =
            serde_json::from_slice(&fs::read(frozen.join("rig.json")).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        check_files(&frozen, &actual, &rig)?;
        sync::write_lock(&frozen, &owner_lock(&s.session_id))?;
        r.check(s)?;
        review::publish_new(&frozen, &dir).map_err(|e| {
            format!(
                "Cannot create {} ({e}): review another destination",
                dir.display()
            )
        })?;
        close_open_project(s, false)?;
        reindex(&dir);
        blockloom_core::hub::bind_new_project(&dir);
        library::remember(&dir);
        let revision = sync::read_revision(&dir);
        s.open = Some(OpenProject::new(actual, dir.clone(), revision, true, false));
        s.workbench_rehearsal = None;
        s.workbench_status = None;
        s.library = library::list();
        sync_ide(&dir);
        emit(app, s);
        Ok(json!({"path":dir,"revision":revision}))
    }
}

pub(crate) fn dispatch(
    state: &SharedState,
    app: &AppHandle,
    cmd: &str,
    args: Value,
) -> Result<Value, String> {
    let request: Request = serde_json::from_value(args)
        .map_err(|e| format!("Invalid family request ({e}): check the recipe fields"))?;
    let mut s = lock(state)?;
    if cmd == "creature_kit_status" {
        let r = Review::load(
            &s,
            request.expected_project,
            request.surfaces,
            request.template,
        )?;
        let response = json!({"family":r.original,"review":r.id,"copy":r.source.is_some(),"surfaces":matches!(&r.original,Edit::Surfaces(_)),"hints":r.hints});
        s.creature_kit_review = Some(Box::new(r));
        return Ok(response);
    }
    let r = s
        .creature_kit_review
        .as_ref()
        .filter(|r| Some(&r.id) == request.review.as_ref())
        .ok_or_else(stale)?;
    if cmd == "creature_kit_cancel" {
        s.creature_kit_review = None;
        return Ok(Value::Null);
    }
    r.check(&s)?;
    let family = request.family.ok_or_else(stale)?;
    if cmd == "creature_kit_preview" {
        let r = s.creature_kit_review.as_mut().unwrap();
        r.ready = None;
        let preview = r.preview(family)?;
        let response =
            json!({"token":preview.token,"path":preview.destination,"cost":preview.cost});
        r.ready = Some(preview);
        return Ok(response);
    }
    let p = s
        .creature_kit_review
        .as_mut()
        .unwrap()
        .ready
        .take()
        .ok_or_else(stale)?;
    if Some(p.token.as_str()) != request.token.as_deref() || p.family != family {
        return Err(stale());
    }
    let review = s.creature_kit_review.take().unwrap();
    p.publish(&review, &mut s, app)
}
