//! One block canvas in the document.
//!
//! Scripts are a Loro movable tree: a strand node holds its instructions in
//! order, an instruction node holds one body node per branch slot, and a body
//! node holds that branch's instructions. Nodes carry blockstitch's own ids,
//! so a drag is a tree move, not a delete plus an insert. Each instruction's
//! fields (bodies left out) are one register per field, so two people editing
//! different inputs of one block both keep their edit.
//!
//! Variables, lists and dicts get a stable key, and blocks store that key in
//! place of the name. A rename is then one register, and every block that
//! reads the variable follows it, even when two people rename it at once.

use crate::Report;
use crate::keyed::{
    get_json, get_str, keys_with, longest_increasing, read_order, set_json, set_str, write_order,
};
use blockstitch_core::graph::{BlockGraph, BlockKind, Comment, FloatingValue, Instruction, Strand};
use loro::{Frontiers, LoroDoc, LoroMap, LoroTree, TreeID, TreeParentId};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::{HashMap, HashSet};

/// Names to stable keys, as tokens blocks store in place of a name.
#[derive(Default, Clone)]
pub(crate) struct Names {
    pub var: HashMap<String, String>,
    pub list: HashMap<String, String>,
    pub dict: HashMap<String, String>,
}

impl Names {
    /// `self` (an actor's own) shadowing `outer` (the project's globals).
    fn over(&self, outer: &Names) -> Names {
        let pick = |own: &HashMap<String, String>, out: &HashMap<String, String>| {
            let mut all = out.clone();
            all.extend(own.iter().map(|(k, v)| (k.clone(), v.clone())));
            all
        };
        Names {
            var: pick(&self.var, &outer.var),
            list: pick(&self.list, &outer.list),
            dict: pick(&self.dict, &outer.dict),
        }
    }

    fn rename<K: BlockKind>(&self, ins: &mut Instruction<K>) {
        for (from, to) in &self.var {
            ins.rename_var(from, to);
        }
        for (from, to) in &self.list {
            ins.rename_list(from, to);
        }
        for (from, to) in &self.dict {
            ins.rename_dict(from, to);
        }
    }

    fn rename_value(&self, value: &mut blockstitch_core::value::Value) {
        for (from, to) in &self.var {
            value.rename_var(from, to);
        }
        for (from, to) in &self.list {
            blockstitch_core::graph::rename_list_in_value(value, from, to);
        }
        for (from, to) in &self.dict {
            blockstitch_core::graph::rename_dict_in_value(value, from, to);
        }
    }
}

fn token(kind: char, key: &str) -> String {
    format!("\u{1}{kind}:{key}")
}

fn new_key() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

// ─── Declarations ────────────────────────────────────────────────────────

/// Writes one kind of declaration (`var`, `list`, `dict`) under `scope`,
/// answering name -> token. A name that vanished while another appeared in
/// its place is a rename and keeps its key.
pub(crate) fn write_defs<T: Serialize>(
    doc: &LoroDoc,
    scope: &str,
    kind: &str,
    defs: &[T],
) -> HashMap<String, String> {
    let order = doc.get_movable_list(format!("{scope}:{kind}s"));
    let map = doc.get_map(format!("{scope}:{kind}"));
    let current: Vec<(String, String)> = read_order(&order)
        .into_iter()
        .map(|key| {
            let name = get_str(&map, &format!("n:{key}")).unwrap_or_default();
            (key, name)
        })
        .collect();
    let split: Vec<(String, serde_json::Value)> = defs
        .iter()
        .map(|d| {
            let mut v = serde_json::to_value(d).expect("serializable");
            let name = v
                .as_object_mut()
                .and_then(|o| o.remove("name"))
                .and_then(|n| n.as_str().map(str::to_string))
                .unwrap_or_default();
            (name, v)
        })
        .collect();
    let mut keys: Vec<Option<String>> = vec![None; split.len()];
    let mut used = vec![false; current.len()];
    for (i, (name, _)) in split.iter().enumerate() {
        if let Some(j) = current
            .iter()
            .enumerate()
            .position(|(j, c)| !used[j] && &c.1 == name)
        {
            used[j] = true;
            keys[i] = Some(current[j].0.clone());
        }
    }
    let mut spare = current
        .iter()
        .enumerate()
        .filter(|(j, _)| !used[*j])
        .map(|(_, c)| c.0.clone());
    for key in keys.iter_mut().filter(|k| k.is_none()) {
        *key = Some(spare.next().unwrap_or_else(new_key));
    }
    let keys: Vec<String> = keys.into_iter().map(Option::unwrap).collect();
    let mut names = HashMap::new();
    let tag = kind.chars().next().unwrap();
    for (key, (name, rest)) in keys.iter().zip(&split) {
        set_str(&map, &format!("n:{key}"), name);
        set_json(&map, &format!("d:{key}"), rest);
        names.insert(name.clone(), token(tag, key));
    }
    write_order(&order, &keys);
    names
}

/// The declarations of one kind, plus token -> name for every key ever
/// declared here, so a block that reads a deleted variable keeps its name.
/// Two keys with one name (both people added `score`) read as one.
pub(crate) fn read_defs<T: DeserializeOwned>(
    doc: &LoroDoc,
    scope: &str,
    kind: &str,
    report: &mut Report,
) -> (Vec<T>, HashMap<String, String>) {
    let order = doc.get_movable_list(format!("{scope}:{kind}s"));
    let map = doc.get_map(format!("{scope}:{kind}"));
    let tag = kind.chars().next().unwrap();
    let mut tokens = HashMap::new();
    for key in keys_with(&map, "n:") {
        let name = get_str(&map, &format!("n:{key}")).unwrap_or_default();
        tokens.insert(token(tag, &key), name);
    }
    let mut defs = Vec::new();
    let mut seen = HashSet::new();
    for key in read_order(&order) {
        let name = get_str(&map, &format!("n:{key}")).unwrap_or_default();
        if !seen.insert(name.clone()) {
            report.merged_names.push(format!("{scope} {kind} {name}"));
            continue;
        }
        let mut v: serde_json::Value =
            get_json(&map, &format!("d:{key}")).unwrap_or(serde_json::json!({}));
        if let Some(o) = v.as_object_mut() {
            o.insert("name".into(), name.clone().into());
        }
        match serde_json::from_value(v) {
            Ok(def) => defs.push(def),
            Err(e) => report.invalid.push(format!("{scope} {kind} {name}: {e}")),
        }
    }
    (defs, tokens)
}

/// A project's global declarations, as tokens for the actors to use.
pub(crate) fn write_globals(
    doc: &LoroDoc,
    vars: &[blockstitch_core::graph::VariableDef],
    lists: &[blockstitch_core::graph::ListDef],
    dicts: &[blockstitch_core::graph::DictDef],
) -> Names {
    Names {
        var: write_defs(doc, "global", "var", vars),
        list: write_defs(doc, "global", "list", lists),
        dict: write_defs(doc, "global", "dict", dicts),
    }
}

// ─── The canvas ──────────────────────────────────────────────────────────

pub(crate) fn write_graph<K: BlockKind>(
    doc: &LoroDoc,
    scope: &str,
    graph: &BlockGraph<K>,
    globals: &Names,
) {
    let own = Names {
        var: write_defs(doc, scope, "var", &graph.variables),
        list: write_defs(doc, scope, "list", &graph.lists),
        dict: write_defs(doc, scope, "dict", &graph.dicts),
    };
    let names = own.over(globals);
    write_tree(doc, scope, &graph.strands, &names);
    let floating: Vec<(String, String)> = graph
        .floating_values
        .iter()
        .map(|f| {
            let mut f = f.clone();
            names.rename_value(&mut f.value);
            (f.id.clone(), serde_json::to_string(&f).unwrap())
        })
        .collect();
    write_items(doc, scope, "floating", &floating);
    let comments: Vec<(String, String)> = graph
        .comments
        .iter()
        .map(|c| (c.id.clone(), serde_json::to_string(c).unwrap()))
        .collect();
    write_items(doc, scope, "comment", &comments);
    let defs: Vec<(String, String)> = graph
        .block_defs
        .iter()
        .map(|d| (d.id.clone(), serde_json::to_string(d).unwrap()))
        .collect();
    write_items(doc, scope, "blockdef", &defs);
}

pub(crate) fn read_graph<K: BlockKind>(
    doc: &LoroDoc,
    scope: &str,
    globals: &HashMap<String, String>,
    report: &mut Report,
) -> BlockGraph<K> {
    let (variables, mut back) = read_defs(doc, scope, "var", report);
    let (lists, l) = read_defs(doc, scope, "list", report);
    let (dicts, d) = read_defs(doc, scope, "dict", report);
    back.extend(l);
    back.extend(d);
    let mut all = globals.clone();
    all.extend(back);
    let untoken = untokens(&all);
    let mut strands = read_tree::<K>(doc, scope, report);
    for strand in &mut strands {
        for ins in &mut strand.instructions {
            untoken.rename(ins);
        }
    }
    let floating_values = read_items::<FloatingValue>(doc, scope, "floating", report)
        .into_iter()
        .map(|mut f| {
            untoken.rename_value(&mut f.value);
            f
        })
        .collect();
    let comments = read_items::<Comment>(doc, scope, "comment", report);
    let block_defs = read_items(doc, scope, "blockdef", report);
    BlockGraph {
        strands,
        floating_values,
        comments,
        variables,
        lists,
        dicts,
        block_defs,
    }
}

/// token -> name, split by kind, for [`Names::rename`].
fn untokens(all: &HashMap<String, String>) -> Names {
    let mut names = Names::default();
    for (tok, name) in all {
        let target = match tok.chars().nth(1) {
            Some('v') => &mut names.var,
            Some('l') => &mut names.list,
            _ => &mut names.dict,
        };
        target.insert(tok.clone(), name.clone());
    }
    names
}

/// Whole-record items (comments, floating values, custom block defs): one
/// register each, in an ordered list.
fn write_items(doc: &LoroDoc, scope: &str, kind: &str, items: &[(String, String)]) {
    let order = doc.get_movable_list(format!("{scope}:{kind}s"));
    let map = doc.get_map(format!("{scope}:{kind}"));
    for (id, json) in items {
        set_str(&map, id, json);
    }
    let ids: Vec<String> = items.iter().map(|(id, _)| id.clone()).collect();
    write_order(&order, &ids);
}

fn read_items<T: DeserializeOwned>(
    doc: &LoroDoc,
    scope: &str,
    kind: &str,
    report: &mut Report,
) -> Vec<T> {
    let order = doc.get_movable_list(format!("{scope}:{kind}s"));
    let map = doc.get_map(format!("{scope}:{kind}"));
    read_order(&order)
        .into_iter()
        .filter_map(|id| match get_json(&map, &id) {
            Some(item) => Some(item),
            None => {
                report.invalid.push(format!("{scope} {kind} {id}"));
                None
            }
        })
        .collect()
}

// ─── The script tree ─────────────────────────────────────────────────────

const KIND: &str = "k";
const STRAND: &str = "s";
const INSTR: &str = "i";
const BODY: &str = "b";

fn tree(doc: &LoroDoc, scope: &str) -> LoroTree {
    let tree = doc.get_tree(format!("{scope}:tree"));
    if !tree.is_fractional_index_enabled() {
        tree.enable_fractional_index(0);
    }
    tree
}

/// The live nodes of a tree, found by blockstitch id.
struct Index {
    strands: HashMap<String, TreeID>,
    instrs: HashMap<String, TreeID>,
    /// (instruction node, slot) -> its body nodes.
    bodies: HashMap<(TreeID, u8), TreeID>,
}

/// Which nodes reach the root: a deleted node's whole subtree is gone.
fn live_nodes(tree: &LoroTree) -> HashSet<TreeID> {
    let parents: HashMap<TreeID, TreeParentId> = tree
        .get_nodes(true)
        .into_iter()
        .map(|n| (n.id, n.parent))
        .collect();
    let mut live = HashSet::new();
    for &id in parents.keys() {
        let mut at = id;
        let mut steps = 0;
        loop {
            match parents.get(&at) {
                Some(TreeParentId::Root) => {
                    live.insert(id);
                    break;
                }
                Some(TreeParentId::Node(p)) if steps < 100_000 => {
                    at = *p;
                    steps += 1;
                }
                _ => break,
            }
        }
    }
    live
}

impl Index {
    fn build(tree: &LoroTree) -> Index {
        let mut index = Index {
            strands: HashMap::new(),
            instrs: HashMap::new(),
            bodies: HashMap::new(),
        };
        for node in tree.get_nodes(true) {
            if !live_nodes_contains(tree, node.id) {
                continue;
            }
            let meta = tree.get_meta(node.id).unwrap();
            match get_str(&meta, KIND).as_deref() {
                Some(STRAND) => {
                    index
                        .strands
                        .insert(get_str(&meta, "id").unwrap_or_default(), node.id);
                }
                Some(INSTR) => {
                    index
                        .instrs
                        .insert(get_str(&meta, "id").unwrap_or_default(), node.id);
                }
                Some(BODY) => {
                    if let (TreeParentId::Node(parent), Some(slot)) =
                        (node.parent, get_json::<u8>(&meta, "slot"))
                    {
                        index.bodies.entry((parent, slot)).or_insert(node.id);
                    }
                }
                _ => {}
            }
        }
        index
    }
}

fn live_nodes_contains(tree: &LoroTree, id: TreeID) -> bool {
    let mut at = id;
    for _ in 0..100_000 {
        match tree.parent(at) {
            Some(TreeParentId::Root) => return true,
            Some(TreeParentId::Node(p)) => at = p,
            _ => return false,
        }
    }
    false
}

fn write_tree<K: BlockKind>(doc: &LoroDoc, scope: &str, strands: &[Strand<K>], names: &Names) {
    let tree = tree(doc, scope);
    let mut index = Index::build(&tree);
    let mut kept = HashSet::new();
    let mut desired = Vec::new();
    for strand in strands {
        let node = match index.strands.get(&strand.id) {
            Some(&n) => n,
            None => {
                let n = tree.create(TreeParentId::Root).unwrap();
                let meta = tree.get_meta(n).unwrap();
                meta.insert(KIND, STRAND).unwrap();
                meta.insert("id", strand.id.as_str()).unwrap();
                index.strands.insert(strand.id.clone(), n);
                n
            }
        };
        let meta = tree.get_meta(node).unwrap();
        set_json(&meta, "x", &strand.x);
        set_json(&meta, "y", &strand.y);
        write_list(
            &tree,
            &mut index,
            node,
            &strand.instructions,
            names,
            &mut kept,
        );
        desired.push(node);
    }
    arrange(&tree, TreeParentId::Root, &desired);
    // Strand nodes stay when emptied: a drag empties one while a concurrent
    // drag may still be moving blocks into it. Empty strands don't read.
    for (id, node) in &index.instrs {
        if !kept.contains(id) && live_nodes_contains(&tree, *node) {
            tree.delete(*node).unwrap();
        }
    }
}

fn write_list<K: BlockKind>(
    tree: &LoroTree,
    index: &mut Index,
    parent: TreeID,
    list: &[Instruction<K>],
    names: &Names,
    kept: &mut HashSet<String>,
) {
    let mut desired = Vec::new();
    for ins in list {
        kept.insert(ins.id.clone());
        let node = match index.instrs.get(&ins.id) {
            Some(&n) => n,
            None => {
                let n = tree.create(TreeParentId::Node(parent)).unwrap();
                let meta = tree.get_meta(n).unwrap();
                meta.insert(KIND, INSTR).unwrap();
                meta.insert("id", ins.id.as_str()).unwrap();
                index.instrs.insert(ins.id.clone(), n);
                n
            }
        };
        write_fields(&tree.get_meta(node).unwrap(), &ins.kind, names);
        for slot in 0..K::BODY_SLOTS {
            let Some(body) = ins.kind.body(slot) else {
                continue;
            };
            let body_node = match index.bodies.get(&(node, slot)) {
                Some(&b) => b,
                None => {
                    let b = tree.create(TreeParentId::Node(node)).unwrap();
                    let meta = tree.get_meta(b).unwrap();
                    meta.insert(KIND, BODY).unwrap();
                    set_json(&meta, "slot", &slot);
                    index.bodies.insert((node, slot), b);
                    b
                }
            };
            write_list(tree, index, body_node, body, names, kept);
        }
        desired.push(node);
    }
    arrange(tree, TreeParentId::Node(parent), &desired);
}

/// One register per field of the kind, bodies emptied and names tokenized.
fn write_fields<K: BlockKind>(meta: &LoroMap, kind: &K, names: &Names) {
    let mut ins = Instruction {
        id: String::new(),
        kind: kind.clone(),
    };
    for slot in 0..K::BODY_SLOTS {
        if let Some(body) = ins.kind.body_mut(slot) {
            body.clear();
        }
    }
    names.rename(&mut ins);
    let value = serde_json::to_value(&ins.kind).expect("serializable kind");
    let fields: serde_json::Map<String, serde_json::Value> = match value {
        serde_json::Value::Object(o) => o,
        other => [("".to_string(), other)].into_iter().collect(),
    };
    for (key, v) in &fields {
        set_str(meta, &format!("f:{key}"), &v.to_string());
    }
    for key in keys_with(meta, "f:") {
        if !fields.contains_key(&key) {
            meta.delete(&format!("f:{key}")).unwrap();
        }
    }
}

fn read_fields<K: BlockKind>(meta: &LoroMap) -> Result<K, String> {
    let mut object = serde_json::Map::new();
    for key in keys_with(meta, "f:") {
        let raw = get_str(meta, &format!("f:{key}")).unwrap_or_default();
        object.insert(key, serde_json::from_str(&raw).map_err(|e| e.to_string())?);
    }
    let value = match object.remove("") {
        Some(bare) if object.is_empty() => bare,
        _ => serde_json::Value::Object(object),
    };
    serde_json::from_value(value).map_err(|e| e.to_string())
}

/// Puts `desired` under `parent` in that order with as few moves as it can.
/// Other children of `parent` (empty strands, body nodes) are left alone.
fn arrange(tree: &LoroTree, parent: TreeParentId, desired: &[TreeID]) {
    let want: HashSet<TreeID> = desired.iter().copied().collect();
    let mut cur: Vec<TreeID> = tree
        .children(parent)
        .unwrap_or_default()
        .into_iter()
        .filter(|c| want.contains(c))
        .collect();
    let positions: Vec<Option<usize>> = desired
        .iter()
        .map(|d| cur.iter().position(|c| c == d))
        .collect();
    let stay = longest_increasing(&positions);
    for (i, &d) in desired.iter().enumerate() {
        if stay[i] {
            continue;
        }
        if i == 0 {
            match cur.first() {
                Some(&first) if first == d => continue,
                Some(&first) => tree.mov_before(d, first).unwrap(),
                None => tree.mov(d, parent).unwrap(),
            }
            cur.retain(|c| *c != d);
            cur.insert(0, d);
        } else {
            let prev = desired[i - 1];
            let at = cur.iter().position(|c| *c == prev).unwrap();
            if cur.get(at + 1) == Some(&d) {
                continue;
            }
            tree.mov_after(d, prev).unwrap();
            cur.retain(|c| *c != d);
            let at = cur.iter().position(|c| *c == prev).unwrap();
            cur.insert(at + 1, d);
        }
    }
}

fn read_tree<K: BlockKind>(doc: &LoroDoc, scope: &str, report: &mut Report) -> Vec<Strand<K>> {
    let tree = tree(doc, scope);
    let mut seen = HashSet::new();
    let mut strands = Vec::new();
    for node in tree.children(TreeParentId::Root).unwrap_or_default() {
        let meta = tree.get_meta(node).unwrap();
        if get_str(&meta, KIND).as_deref() != Some(STRAND) {
            continue;
        }
        let instructions = read_list::<K>(&tree, node, scope, &mut seen, report);
        if instructions.is_empty() {
            continue;
        }
        strands.push(Strand {
            id: get_str(&meta, "id").unwrap_or_default(),
            x: get_json(&meta, "x").unwrap_or(0),
            y: get_json(&meta, "y").unwrap_or(0),
            instructions,
        });
    }
    strands
}

fn read_list<K: BlockKind>(
    tree: &LoroTree,
    parent: TreeID,
    scope: &str,
    seen: &mut HashSet<String>,
    report: &mut Report,
) -> Vec<Instruction<K>> {
    let mut out = Vec::new();
    for node in tree
        .children(TreeParentId::Node(parent))
        .unwrap_or_default()
    {
        let meta = tree.get_meta(node).unwrap();
        if get_str(&meta, KIND).as_deref() != Some(INSTR) {
            continue;
        }
        let id = get_str(&meta, "id").unwrap_or_default();
        if !seen.insert(id.clone()) {
            report.duplicates.push(id);
            continue;
        }
        let mut kind = match read_fields::<K>(&meta) {
            Ok(kind) => kind,
            Err(e) => {
                report.invalid.push(format!("{scope} block {id}: {e}"));
                continue;
            }
        };
        for child in tree.children(TreeParentId::Node(node)).unwrap_or_default() {
            let cmeta = tree.get_meta(child).unwrap();
            if get_str(&cmeta, KIND).as_deref() != Some(BODY) {
                continue;
            }
            let slot: u8 = get_json(&cmeta, "slot").unwrap_or(0);
            let list = read_list::<K>(tree, child, scope, seen, report);
            match kind.body_mut(slot) {
                Some(body) => body.extend(list),
                None => report.orphaned.extend(list.into_iter().map(|i| i.id)),
            }
        }
        out.push(Instruction { id, kind });
    }
    out
}

/// Instructions that are gone only because a block they sat in was deleted
/// by someone who never saw them land there: the insert into an `if` that
/// was deleted at the same time. A delete of a block that was already
/// inside doesn't count; that's the delete working as asked.
pub(crate) fn orphans(doc: &LoroDoc, scope: &str) -> Vec<String> {
    let tree = tree(doc, scope);
    let nodes: HashMap<TreeID, loro::TreeNode> = tree
        .get_nodes(true)
        .into_iter()
        .map(|n| (n.id, n))
        .collect();
    let live = live_nodes(&tree);
    let mut found = Vec::new();
    for node in nodes.values() {
        if live.contains(&node.id) || !matches!(node.parent, TreeParentId::Node(_)) {
            continue;
        }
        let meta = tree.get_meta(node.id).unwrap();
        if get_str(&meta, KIND).as_deref() != Some(INSTR) {
            continue;
        }
        // Walk up to the node whose own delete took this one with it.
        let mut at = node;
        let mut deleted_by = None;
        for _ in 0..100_000 {
            match at.parent {
                TreeParentId::Node(p) => match nodes.get(&p) {
                    Some(n) => at = n,
                    None => break,
                },
                TreeParentId::Deleted => {
                    deleted_by = tree.get_last_move_id(&at.id);
                    break;
                }
                _ => break,
            }
        }
        let Some(delete) = deleted_by else { continue };
        let Some(seen) = doc.frontiers_to_vv(&Frontiers::from_id(delete)) else {
            continue;
        };
        let Some(moved) = tree.get_last_move_id(&node.id) else {
            continue;
        };
        if !seen.includes_id(moved) {
            found.push(get_str(&meta, "id").unwrap_or_default());
        }
    }
    found.sort();
    found
}
