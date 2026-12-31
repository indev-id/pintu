//! Who has to say yes. A rule has levels that come one after the other. In each level either one of the people named is
//! enough (or), or every one of them is needed (and). Nobody approves their own request, and nobody counts twice.

use super::auth::Role;
use super::db::Js;
use super::error::{ApiResult, AppError};
use pintu_core::fmt_minutes;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sort {
    User,
    /// Anyone in a team.
    Team,
    Admins,
    /// Whoever runs a workspace that the thing is in. A rule counts for many things, so it has no number here. When it is
    /// looked up for one of them, `for_thing` fills that in.
    Managers,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Named {
    pub kind: Sort,
    #[serde(default)]
    pub id: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Any,
    All,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub mode: Mode,
    pub who: Vec<Named>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Rule {
    #[serde(default)]
    pub id: i64,
    pub name: String,
    pub steps: Vec<Step>,
    pub max_minutes: i64,
    /// Allow requests without an end.
    pub permanent: bool,
    /// Ask for a one-time code at every use.
    pub otp_use: bool,
    pub otp_approve: bool,
    /// Send approvers a code that they can pass on instead of signing in.
    pub codes: bool,
    #[serde(default)]
    pub is_default: bool,
}

impl Rule {
    /// With the managers of this one resource where it says "managers".
    pub fn for_thing(&self, resource: i64) -> Rule {
        let mut r = self.clone();
        for n in r.steps.iter_mut().flat_map(|s| s.who.iter_mut()).filter(|n| n.kind == Sort::Managers) {
            n.id = resource;
        }
        r
    }
    /// An error for a time that is too long for it.
    pub fn allows(&self, minutes: Option<i64>) -> ApiResult<()> {
        match minutes {
            Some(m) if !(5..=self.max_minutes).contains(&m) => Err(AppError::bad(format!("Choose between 5 minutes and {}", fmt_minutes(self.max_minutes)))),
            None if !self.permanent => Err(AppError::bad(format!("Access here always ends. The longest is {}", fmt_minutes(self.max_minutes)))),
            _ => Ok(()),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Person {
    pub name: String,
    pub email: String,
    pub role: Role,
    /// The manager who invited them, as long as no admin has said that they are real. Otherwise a manager could invite
    /// themselves under another name, and give that one everything.
    pub brought_by: Option<i64>,
}

pub struct Team {
    pub name: String,
    pub members: HashSet<i64>,
}

#[derive(Default)]
pub struct Workspace {
    pub members: HashSet<i64>,
    /// The ones of them who run it: they bring in people, and decide where a rule says so.
    pub managers: HashSet<i64>,
    pub things: HashSet<i64>,
}

/// Everyone who still has an account, and what they belong to.
#[derive(Default)]
pub struct People {
    pub all: HashMap<i64, Person>,
    pub admins: HashSet<i64>,
    pub teams: HashMap<i64, Team>,
    pub workspaces: HashMap<i64, Workspace>,
}

impl People {
    pub fn load(c: &Connection) -> ApiResult<People> {
        let mut p = People::default();
        let mut q = c.prepare_cached("SELECT id,name,email,role,brought_by FROM users WHERE removed=0")?;
        for r in q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, String>(3)?, r.get(4)?)))? {
            let (id, name, email, role, brought_by) = r?;
            let role = Role::parse(&role).ok_or_else(|| AppError::Internal(format!("{email} has the unknown role {role}")))?;
            if role == Role::Admin {
                p.admins.insert(id);
            }
            p.all.insert(id, Person { name, email, role, brought_by });
        }
        let mut q = c.prepare_cached("SELECT id,name FROM teams")?;
        for r in q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))? {
            let (id, name) = r?;
            p.teams.insert(id, Team { name, members: HashSet::new() });
        }
        let mut q = c.prepare_cached("SELECT team_id,user_id FROM team_members")?;
        for r in q.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
            let (t, u) = r?;
            if let (Some(t), true) = (p.teams.get_mut(&t), p.all.contains_key(&u)) {
                t.members.insert(u);
            }
        }
        let mut q = c.prepare_cached("SELECT workspace_id,user_id,manager FROM workspace_members")?;
        for r in q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))? {
            let (workspace, u, manager): (i64, i64, bool) = r?;
            if p.all.contains_key(&u) {
                let w = p.workspaces.entry(workspace).or_default();
                w.members.insert(u);
                if manager {
                    w.managers.insert(u);
                }
            }
        }
        let mut q = c.prepare_cached("SELECT workspace_id,resource_id FROM workspace_resources")?;
        for r in q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))? {
            let (workspace, thing) = r?;
            p.workspaces.entry(workspace).or_default().things.insert(thing);
        }
        Ok(p)
    }

    pub fn of(&self, n: &Named) -> HashSet<i64> {
        match n.kind {
            Sort::User => self.all.contains_key(&n.id).then_some(n.id).into_iter().collect(),
            Sort::Team => self.teams.get(&n.id).map(|t| t.members.clone()).unwrap_or_default(),
            Sort::Admins => self.admins.clone(),
            Sort::Managers => self.workspaces.values().filter(|w| w.things.contains(&n.id)).flat_map(|w| w.managers.iter().copied()).collect(),
        }
    }

    /// Admins and auditors see everything that there is.
    pub fn sees_all(&self, id: i64) -> bool {
        self.all.get(&id).is_some_and(|p| p.role != Role::Member)
    }
    /// Whose yes doesn't count for this person: their own, and that of the manager who brought them in.
    fn biased(&self, asks: i64) -> [Option<i64>; 2] {
        [Some(asks), self.all.get(&asks).and_then(|p| p.brought_by)]
    }
    pub fn in_team(&self, team: i64, user: i64) -> bool {
        self.teams.get(&team).is_some_and(|t| t.members.contains(&user))
    }
    pub fn in_workspace(&self, workspace: i64, user: i64) -> bool {
        self.workspaces.get(&workspace).is_some_and(|w| w.members.contains(&user))
    }
    /// Does this manager run a workspace that both the other one and the thing are in?
    pub fn looks_after(&self, manager: i64, user: i64, thing: i64) -> bool {
        self.workspaces.values().any(|w| w.managers.contains(&manager) && w.members.contains(&user) && w.things.contains(&thing))
    }

    /// The levels as others read them: who is named, and with `faces` also who that is in person. Without the one who asks,
    /// because nobody approves their own request.
    pub fn flow(&self, steps: &[Step], asks: Option<i64>, faces: bool) -> Vec<Value> {
        /// Enough to see who that is. A team can have hundreds.
        const SHOWN: usize = 50;
        let out = asks.map_or([None; 2], |a| self.biased(a));
        let named = |n: &Named| {
            let mut v = json!({ "kind": n.kind, "id": n.id, "name": self.label(n) });
            if faces {
                let all = self.of(n);
                v["you"] = json!(asks.is_some_and(|a| all.contains(&a)));
                let mut p: Vec<_> = all.into_iter().filter(|p| !out.contains(&Some(*p))).filter_map(|p| self.all.get(&p).map(|x| (&x.name, &x.email, p))).collect();
                p.sort_by_key(|x| (x.0.to_lowercase(), x.2));
                v["count"] = json!(p.len());
                v["people"] = p.into_iter().take(SHOWN).map(|(name, email, id)| json!({ "id": id, "name": name, "email": email })).collect();
            }
            v
        };
        steps.iter().map(|s| json!({ "mode": s.mode, "who": s.who.iter().map(named).collect::<Vec<_>>() })).collect()
    }

    pub fn label(&self, n: &Named) -> String {
        match n.kind {
            Sort::User => self.all.get(&n.id).map(|x| x.name.clone()).unwrap_or_else(|| "Someone who left".into()),
            Sort::Team => self.teams.get(&n.id).map(|t| t.name.clone()).unwrap_or_else(|| "A deleted team".into()),
            Sort::Admins => "Admins".into(),
            Sort::Managers => "Workspace managers".into(),
        }
    }

    /// In a sentence about who has to say yes.
    fn one_of(&self, n: &Named) -> String {
        match n.kind {
            Sort::User => self.label(n),
            Sort::Team => format!("someone in {}", self.label(n)),
            Sort::Admins => "an admin".into(),
            Sort::Managers => "a manager of the workspace".into(),
        }
    }
}

/// One yes that is needed: in which level, and who may give it.
struct Slot<'a> {
    step: usize,
    named: &'a [Named],
    who: HashSet<i64>,
}

/// Where a request stands. Works out once who may do what, so asking it about many people costs little.
pub struct Progress<'a> {
    people: &'a People,
    requester: i64,
    levels: usize,
    slots: Vec<Slot<'a>>,
    /// Who said yes so far, and in which level.
    given: &'a [(usize, i64)],
}

impl<'a> Progress<'a> {
    pub fn new(steps: &'a [Step], people: &'a People, requester: i64, given: &'a [(usize, i64)]) -> Self {
        let mut slots = vec![];
        for (step, s) in steps.iter().enumerate() {
            match s.mode {
                Mode::Any => slots.push(Slot { step, named: &s.who, who: s.who.iter().flat_map(|n| people.of(n)).collect() }),
                Mode::All => slots.extend(s.who.iter().map(|n| Slot { step, named: std::slice::from_ref(n), who: people.of(n) })),
            }
        }
        for s in &mut slots {
            s.who.retain(|p| !people.biased(requester).contains(&Some(*p)));
        }
        Progress { people, requester, levels: steps.len(), slots, given }
    }

    /// Give as many slots as possible someone of their own, and say who sits where. (Kuhn's algorithm.)
    fn seats(options: &[Vec<i64>]) -> HashMap<i64, usize> {
        fn seat(i: usize, options: &[Vec<i64>], taken: &mut HashMap<i64, usize>, tried: &mut HashSet<i64>) -> bool {
            for p in &options[i] {
                if !tried.insert(*p) {
                    continue;
                }
                let free = match taken.get(p).copied() {
                    None => true,
                    Some(other) => seat(other, options, taken, tried),
                };
                if free {
                    taken.insert(*p, i);
                    return true;
                }
            }
            false
        }
        let mut taken = HashMap::new();
        for i in 0..options.len() {
            seat(i, options, &mut taken, &mut HashSet::new());
        }
        taken
    }

    fn at(&self, step: usize) -> Vec<&Slot<'a>> {
        self.slots.iter().filter(|s| s.step == step).collect()
    }

    /// Which slots of this level are filled, when these people said yes.
    fn filled(&self, step: usize, given: &[(usize, i64)]) -> HashSet<usize> {
        let options: Vec<Vec<i64>> = self.at(step).iter().map(|s| given.iter().filter(|(at, p)| *at == step && s.who.contains(p)).map(|g| g.1).collect()).collect();
        Self::seats(&options).into_values().collect()
    }

    /// The level that is being decided now. None when everyone needed has said yes.
    pub fn current(&self) -> Option<usize> {
        (0..self.levels).find(|s| self.filled(*s, self.given).len() < self.at(*s).len())
    }

    /// Can this still end in a yes, with the people there are?
    fn possible(&self, given: &[(usize, i64)]) -> bool {
        let n = self.slots.len();
        // Someone who already said yes is spent, and only counts where they said it. A slot with as many people as there
        // are slots always finds someone who is free, so looking at more of them changes nothing.
        let options: Vec<Vec<i64>> =
            self.slots.iter().map(|s| s.who.iter().copied().filter(|p| given.iter().find(|g| g.1 == *p).is_none_or(|g| g.0 == s.step)).take(n).collect()).collect();
        Self::seats(&options).len() == n
    }

    pub fn feasible(&self) -> bool {
        self.possible(self.given)
    }

    /// Why this person can't say yes now, or nothing when they can.
    pub fn refuse(&self, person: i64) -> Option<&'static str> {
        if person == self.requester {
            return Some("You can't approve your own request");
        }
        if self.people.biased(self.requester).contains(&Some(person)) {
            return Some("You invited them, so your yes counts once an admin has confirmed that they are real");
        }
        if self.given.iter().any(|g| g.1 == person) {
            return Some("You already approved this request");
        }
        let Some(now) = self.current() else { return Some("This request is already approved") };
        let with: Vec<_> = self.given.iter().copied().chain([(now, person)]).collect();
        if self.filled(now, &with).len() == self.filled(now, self.given).len() {
            return Some("This request doesn't need your approval");
        }
        if !self.possible(&with) {
            return Some("You are needed at a later level, so someone else has to approve this one");
        }
        None
    }

    pub fn can_approve(&self) -> Vec<i64> {
        let Some(now) = self.current() else { return vec![] };
        let named: HashSet<i64> = self.at(now).iter().flat_map(|s| s.who.iter().copied()).collect();
        let mut v: Vec<i64> = named.into_iter().filter(|p| self.refuse(*p).is_none()).collect();
        v.sort();
        v
    }

    /// Every yes that is still missing at this level, in words: "Ana", "an admin", "Budi or someone in Security".
    pub fn missing(&self) -> Vec<String> {
        let Some(now) = self.current() else { return vec![] };
        let filled = self.filled(now, self.given);
        let text = |s: &Slot| {
            let names: Vec<String> = s.named.iter().map(|n| self.people.one_of(n)).collect();
            match names.split_last() {
                Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
                _ => names.concat(),
            }
        };
        self.at(now).into_iter().enumerate().filter(|(i, _)| !filled.contains(i)).map(|(_, s)| text(s)).collect()
    }

    /// Anyone named at any level may say no.
    pub fn can_deny(&self, person: i64) -> bool {
        self.slots.iter().any(|s| s.who.contains(&person))
    }
}

/// All rules, so a page with many resources doesn't look each of them up.
pub struct Rules {
    all: HashMap<i64, Rule>,
    default: i64,
}
impl Rules {
    pub fn load(c: &Connection) -> ApiResult<Rules> {
        let mut q = c.prepare_cached(&format!("SELECT {COLUMNS} FROM rules"))?;
        let all: HashMap<i64, Rule> = q.query_map([], row)?.map(|r| r.map(|r| (r.id, r))).collect::<Result<_, _>>()?;
        let default = all.values().find(|r| r.is_default).map(|r| r.id).ok_or_else(|| AppError::Internal("there is no default rule".into()))?;
        Ok(Rules { all, default })
    }
    /// Without a number, the one that counts wherever no other is chosen.
    pub fn get(&self, id: Option<i64>) -> ApiResult<&Rule> {
        // Never fall back to the default for one that is missing: it could be the weaker one.
        self.all.get(&id.unwrap_or(self.default)).ok_or_else(|| AppError::Internal(format!("rule {id:?} is missing")))
    }
    pub fn list(self) -> Vec<Rule> {
        let mut v: Vec<Rule> = self.all.into_values().collect();
        v.sort_by_key(|r| (!r.is_default, r.name.to_lowercase()));
        v
    }
}

pub fn check(r: &mut Rule, people: &People) -> ApiResult<()> {
    r.name = r.name.trim().to_string();
    if r.name.is_empty() || r.name.chars().count() > 60 {
        return Err(AppError::bad("Give the rule a name of up to 60 characters"));
    }
    if !(5..=525_600).contains(&r.max_minutes) {
        return Err(AppError::bad("The longest time must be between 5 minutes and a year"));
    }
    if r.steps.len() > 5 {
        return Err(AppError::bad("Five levels are the most"));
    }
    for (i, s) in r.steps.iter_mut().enumerate() {
        let mut seen = HashSet::new();
        for n in s.who.iter_mut().filter(|n| matches!(n.kind, Sort::Admins | Sort::Managers)) {
            n.id = 0;
        }
        s.who.retain(|n| seen.insert(*n));
        if s.who.is_empty() || s.who.len() > 20 {
            return Err(AppError::bad(format!("Choose who approves at level {}", i + 1)));
        }
        for n in &s.who {
            let known = match n.kind {
                Sort::User => people.all.contains_key(&n.id),
                Sort::Team => people.teams.contains_key(&n.id),
                Sort::Admins | Sort::Managers => true,
            };
            if !known {
                return Err(AppError::bad(format!("Someone at level {} doesn't exist anymore", i + 1)));
            }
        }
    }
    Ok(())
}

pub const COLUMNS: &str = "id,name,steps,max_minutes,permanent,otp_use,otp_approve,codes,is_default";
pub fn row(r: &rusqlite::Row) -> rusqlite::Result<Rule> {
    Ok(Rule {
        id: r.get(0)?,
        name: r.get(1)?,
        steps: r.get::<_, Js<_>>(2)?.0,
        max_minutes: r.get(3)?,
        permanent: r.get(4)?,
        otp_use: r.get(5)?,
        otp_approve: r.get(6)?,
        codes: r.get(7)?,
        is_default: r.get(8)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn people() -> People {
        let mut p = People::default();
        for i in 1..=6 {
            p.all.insert(i, Person { name: format!("P{i}"), email: format!("p{i}@x.id"), role: Role::Member, brought_by: None });
        }
        p.admins = [1, 2].into();
        p.teams.insert(1, Team { name: "Security".into(), members: [2, 3].into() });
        p
    }
    fn user(id: i64) -> Named {
        Named { kind: Sort::User, id }
    }
    const SECURITY: Named = Named { kind: Sort::Team, id: 1 };
    const ADMINS: Named = Named { kind: Sort::Admins, id: 0 };
    fn step(mode: Mode, who: &[Named]) -> Step {
        Step { mode, who: who.to_vec() }
    }
    fn with<T>(steps: &[Step], requester: i64, given: &[(usize, i64)], f: impl Fn(&Progress) -> T) -> T {
        f(&Progress::new(steps, &people(), requester, given))
    }

    #[test]
    fn or_needs_one() {
        let s = [step(Mode::Any, &[user(3), user(4)])];
        assert_eq!(with(&s, 5, &[], |p| (p.current(), p.can_approve())), (Some(0), vec![3, 4]));
        assert_eq!(with(&s, 5, &[(0, 4)], |p| p.current()), None);
    }

    #[test]
    fn and_needs_everyone() {
        let s = [step(Mode::All, &[user(3), user(4)])];
        assert_eq!(with(&s, 5, &[(0, 3)], |p| (p.current(), p.can_approve())), (Some(0), vec![4]));
        assert_eq!(with(&s, 5, &[(0, 3), (0, 4)], |p| p.current()), None);
    }

    #[test]
    fn levels_come_in_order() {
        let s = [step(Mode::Any, &[user(3)]), step(Mode::Any, &[user(4)])];
        assert!(with(&s, 5, &[], |p| p.refuse(4)).is_some());
        assert_eq!(with(&s, 5, &[(0, 3)], |p| (p.current(), p.can_approve())), (Some(1), vec![4]));
    }

    #[test]
    fn one_person_never_counts_twice() {
        // Person 2 is both an admin and in the team, but that is still one pair of eyes.
        let s = [step(Mode::All, &[ADMINS, SECURITY])];
        assert_eq!(with(&s, 5, &[(0, 2)], |p| (p.current(), p.can_approve())), (Some(0), vec![1, 3]));
        assert_eq!(with(&s, 5, &[(0, 2), (0, 1)], |p| p.current()), None);
        assert_eq!(with(&s, 5, &[(0, 2), (0, 3)], |p| p.current()), None);
    }

    #[test]
    fn nobody_approves_their_own() {
        let s = [step(Mode::Any, &[ADMINS])];
        assert_eq!(with(&s, 1, &[], |p| p.can_approve()), [2]);
        assert!(!with(&[step(Mode::Any, &[user(3)])], 3, &[], |p| p.feasible()));
        assert!(!with(&[step(Mode::All, &[user(3), user(4)])], 3, &[], |p| p.feasible()));
    }

    #[test]
    fn someone_needed_later_is_not_used_up_early() {
        let s = [step(Mode::Any, &[user(3), user(4)]), step(Mode::Any, &[user(3)])];
        assert_eq!(with(&s, 5, &[], |p| (p.feasible(), p.can_approve())), (true, vec![4]));
        // And when nobody else is left, that is known before anyone starts.
        assert!(!with(&s, 4, &[], |p| p.feasible()));
    }

    #[test]
    fn people_who_left_dont_count() {
        let s = [step(Mode::Any, &[user(99)])];
        assert!(!with(&s, 5, &[], |p| p.feasible()));
        assert_eq!(with(&s, 5, &[(0, 99)], |p| p.current()), Some(0));
    }

    #[test]
    fn no_levels_means_no_approval() {
        assert_eq!(with(&[], 5, &[], |p| (p.current(), p.feasible())), (None, true));
    }

    #[test]
    fn what_is_missing_reads_like_a_sentence() {
        let s = [step(Mode::All, &[ADMINS, SECURITY, user(4)])];
        assert_eq!(with(&s, 5, &[], |p| p.missing()), ["an admin", "someone in Security", "P4"]);
        assert_eq!(with(&s, 5, &[(0, 4), (0, 1)], |p| p.missing()), ["someone in Security"]);
        let s = [step(Mode::Any, &[user(3), user(4), SECURITY])];
        assert_eq!(with(&s, 5, &[], |p| p.missing()), ["P3, P4 or someone in Security"]);
        assert!(with(&s, 5, &[(0, 4)], |p| p.missing()).is_empty());
    }

    #[test]
    fn a_huge_team_is_quick() {
        let mut p = people();
        let everyone: HashSet<i64> = (1..=3000).collect();
        for i in &everyone {
            p.all.insert(*i, Person { name: format!("P{i}"), email: String::new(), role: Role::Member, brought_by: None });
        }
        p.teams.insert(2, Team { name: "Everyone".into(), members: everyone });
        let all = Named { kind: Sort::Team, id: 2 };
        let steps = [step(Mode::All, &[all, all, user(7)]), step(Mode::Any, &[user(8)])];
        let start = std::time::Instant::now();
        let v = Progress::new(&steps, &p, 5, &[]).can_approve();
        // Everyone but the one who asks, and the one who is needed later.
        assert_eq!((v.len(), v.contains(&5), v.contains(&8)), (2998, false, false));
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
    }
}
