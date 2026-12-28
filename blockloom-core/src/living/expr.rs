//! The formulas rules are written in: whole numbers, comparisons and keyed
//! dice over what the world holds. It is closed on purpose. A formula can't
//! loop, read a clock or reach the live scene, so the same event gives the
//! same answer near, far and after a reload.
//!
//! `stock.grain >= 5 and chance(1, 3)`, `min(free.grain, count.farmer * 2)`,
//! `field.mood@them == "happy"`.

use super::id::Id;

/// What a name in a formula stands on: `@here`, `@them`, `@river`, `@ada`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Whose {
    /// The region the rule runs in.
    Here,
    /// The entity the rule runs for, or the event is about.
    Them,
    Named(Id),
}

impl Whose {
    pub fn parse(text: &str) -> Result<Self, String> {
        Ok(match text.trim() {
            "" | "here" => Whose::Here,
            "them" => Whose::Them,
            other => Whose::Named(Id::parse(other)?),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Math {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Min,
    Max,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Test {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// A formula, over ids as written or over indexes once compiled.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr<N = Id, W = Whose> {
    Number(i64),
    /// How much of a resource something holds.
    Stock(N, W),
    /// How much more of a resource a region has room for.
    Free(N, W),
    /// Living entities of a kind in a region.
    Count(N, W),
    Field(N, W),
    FieldIs(N, W, String, bool),
    /// How strongly `them` relates to a named entity.
    Relation(N, W),
    RouteOpen(N),
    /// What `them` last heard a field was, which may be out of date.
    Known(N),
    Tick,
    Day,
    Hour,
    /// What the event carried: a signal's number or a shipment's size.
    Amount,
    /// What the last `up to` step couldn't get.
    Short,
    Neg(Box<Self>),
    Not(Box<Self>),
    Math(Math, Box<Self>, Box<Self>),
    Test(Test, Box<Self>, Box<Self>),
    And(Box<Self>, Box<Self>),
    Or(Box<Self>, Box<Self>),
    /// True this many times in that many.
    Chance(Box<Self>, Box<Self>),
    /// 1 to the number of sides.
    Roll(Box<Self>),
    /// How many of a crowd come up, each with the same odds.
    Successes(Box<Self>, Box<Self>, Box<Self>),
}

/// What sort of name a formula holds, for looking it up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    Resource,
    Kind,
    Field,
    Relation,
    Route,
}

impl<N, W> Expr<N, W> {
    /// The number this always is, when it reads nothing.
    pub fn constant(&self) -> Option<i64> {
        match self {
            Expr::Number(n) => Some(*n),
            Expr::Neg(inner) => inner.constant()?.checked_neg(),
            Expr::Math(op, a, b) => math(*op, a.constant()?, b.constant()?).ok(),
            _ => None,
        }
    }

    pub fn walk(&self, see: &mut dyn FnMut(&Self)) {
        see(self);
        match self {
            Expr::Neg(a) | Expr::Not(a) | Expr::Roll(a) => a.walk(see),
            Expr::Math(_, a, b)
            | Expr::Test(_, a, b)
            | Expr::And(a, b)
            | Expr::Or(a, b)
            | Expr::Chance(a, b) => {
                a.walk(see);
                b.walk(see);
            }
            Expr::Successes(a, b, c) => {
                a.walk(see);
                b.walk(see);
                c.walk(see);
            }
            _ => {}
        }
    }

    /// The same formula with every name looked up.
    pub fn resolve<M, X, E>(
        &self,
        name: &mut dyn FnMut(Sort, &N) -> Result<M, E>,
        whose: &mut dyn FnMut(&W) -> Result<X, E>,
    ) -> Result<Expr<M, X>, E> {
        macro_rules! go {
            ($e:expr) => {
                Box::new($e.resolve(name, whose)?)
            };
        }
        Ok(match self {
            Expr::Number(n) => Expr::Number(*n),
            Expr::Stock(n, w) => Expr::Stock(name(Sort::Resource, n)?, whose(w)?),
            Expr::Free(n, w) => Expr::Free(name(Sort::Resource, n)?, whose(w)?),
            Expr::Count(n, w) => Expr::Count(name(Sort::Kind, n)?, whose(w)?),
            Expr::Field(n, w) => Expr::Field(name(Sort::Field, n)?, whose(w)?),
            Expr::FieldIs(n, w, text, is) => {
                Expr::FieldIs(name(Sort::Field, n)?, whose(w)?, text.clone(), *is)
            }
            Expr::Relation(n, w) => Expr::Relation(name(Sort::Relation, n)?, whose(w)?),
            Expr::RouteOpen(n) => Expr::RouteOpen(name(Sort::Route, n)?),
            Expr::Known(n) => Expr::Known(name(Sort::Field, n)?),
            Expr::Tick => Expr::Tick,
            Expr::Day => Expr::Day,
            Expr::Hour => Expr::Hour,
            Expr::Amount => Expr::Amount,
            Expr::Short => Expr::Short,
            Expr::Neg(a) => Expr::Neg(go!(a)),
            Expr::Not(a) => Expr::Not(go!(a)),
            Expr::Math(op, a, b) => Expr::Math(*op, go!(a), go!(b)),
            Expr::Test(op, a, b) => Expr::Test(*op, go!(a), go!(b)),
            Expr::And(a, b) => Expr::And(go!(a), go!(b)),
            Expr::Or(a, b) => Expr::Or(go!(a), go!(b)),
            Expr::Chance(a, b) => Expr::Chance(go!(a), go!(b)),
            Expr::Roll(a) => Expr::Roll(go!(a)),
            Expr::Successes(a, b, c) => Expr::Successes(go!(a), go!(b), go!(c)),
        })
    }
}

/// Why a formula couldn't be worked out while the world ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MathFault {
    TooBig,
    DivideByZero,
}

impl std::fmt::Display for MathFault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            MathFault::TooBig => "a number got too big: use smaller amounts",
            MathFault::DivideByZero => "it divided by zero: check the divisor first",
        })
    }
}

pub fn math(op: Math, a: i64, b: i64) -> Result<i64, MathFault> {
    let answer = match op {
        Math::Add => a.checked_add(b),
        Math::Sub => a.checked_sub(b),
        Math::Mul => a.checked_mul(b),
        // Rounds down, so a share never comes out bigger than it should.
        Math::Div | Math::Rem if b == 0 => return Err(MathFault::DivideByZero),
        Math::Div => a.checked_div_euclid(b),
        Math::Rem => a.checked_rem_euclid(b),
        Math::Min => Some(a.min(b)),
        Math::Max => Some(a.max(b)),
    };
    answer.ok_or(MathFault::TooBig)
}

pub fn test(op: Test, a: i64, b: i64) -> bool {
    match op {
        Test::Eq => a == b,
        Test::Ne => a != b,
        Test::Lt => a < b,
        Test::Le => a <= b,
        Test::Gt => a > b,
        Test::Ge => a >= b,
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(i64),
    Text(String),
    Name(String),
    Symbol(&'static str),
}

const SYMBOLS: [&str; 15] = [
    "==", "!=", "<=", ">=", "<", ">", "+", "-", "*", "/", "%", "(", ")", ",", "@",
];

fn tokens(text: &str) -> Result<Vec<Token>, String> {
    let mut out = Vec::new();
    let mut rest = text.trim_start();
    while let Some(first) = rest.chars().next() {
        if first.is_ascii_digit() {
            let end = rest
                .find(|c: char| !c.is_ascii_digit() && c != '_')
                .unwrap_or(rest.len());
            let digits: String = rest[..end].chars().filter(|c| *c != '_').collect();
            if rest[end..].starts_with('.') {
                return Err(format!(
                    "\"{}\" has a decimal point: use whole numbers, like 3 / 10 for 0.3",
                    text.trim()
                ));
            }
            out.push(Token::Number(digits.parse().map_err(|_| {
                format!("{digits} is too big a number: use a smaller one")
            })?));
            rest = &rest[end..];
        } else if first.is_ascii_alphabetic() || first == '_' {
            let end = rest
                .find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '.' | ':'))
                .unwrap_or(rest.len());
            out.push(Token::Name(rest[..end].to_ascii_lowercase()));
            rest = &rest[end..];
        } else if first == '"' {
            let Some(end) = rest[1..].find('"') else {
                return Err("A quote is left open: close it with \"".to_string());
            };
            out.push(Token::Text(rest[1..=end].to_string()));
            rest = &rest[end + 2..];
        } else if let Some(symbol) = SYMBOLS.iter().find(|s| rest.starts_with(**s)) {
            out.push(Token::Symbol(symbol));
            rest = &rest[symbol.len()..];
        } else {
            return Err(format!(
                "\"{first}\" means nothing in a formula: use numbers, names, + - * / % and comparisons"
            ));
        }
        rest = rest.trim_start();
    }
    Ok(out)
}

const DEEPEST: usize = 32;

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    depth: usize,
}

pub fn parse(text: &str) -> Result<Expr, String> {
    let mut parser = Parser {
        tokens: tokens(text)?,
        at: 0,
        depth: 0,
    };
    if parser.tokens.is_empty() {
        return Err("The formula is empty: type a number or a comparison".to_string());
    }
    let expr = parser.either()?;
    match parser.tokens.get(parser.at) {
        None => Ok(expr),
        Some(extra) => Err(format!(
            "{} doesn't belong there: check the formula \"{}\"",
            spelled(extra),
            text.trim()
        )),
    }
}

fn spelled(token: &Token) -> String {
    match token {
        Token::Number(n) => n.to_string(),
        Token::Text(text) => format!("\"{text}\""),
        Token::Name(name) => format!("\"{name}\""),
        Token::Symbol(symbol) => format!("\"{symbol}\""),
    }
}

impl Parser {
    fn eat(&mut self, symbol: &str) -> bool {
        let found = matches!(self.tokens.get(self.at), Some(Token::Symbol(s)) if *s == symbol);
        self.at += usize::from(found);
        found
    }

    fn word(&mut self, word: &str) -> bool {
        let found = matches!(self.tokens.get(self.at), Some(Token::Name(s)) if s == word);
        self.at += usize::from(found);
        found
    }

    fn need(&mut self, symbol: &str) -> Result<(), String> {
        if self.eat(symbol) {
            Ok(())
        } else {
            Err(format!("The formula is missing a \"{symbol}\": add it"))
        }
    }

    fn either(&mut self) -> Result<Expr, String> {
        self.depth += 1;
        if self.depth > DEEPEST {
            return Err("The formula is nested too deep: split it across two rules".to_string());
        }
        let mut left = self.both()?;
        while self.word("or") {
            left = Expr::Or(left.into(), self.both()?.into());
        }
        self.depth -= 1;
        Ok(left)
    }

    fn both(&mut self) -> Result<Expr, String> {
        let mut left = self.negated()?;
        while self.word("and") {
            left = Expr::And(left.into(), self.negated()?.into());
        }
        Ok(left)
    }

    fn negated(&mut self) -> Result<Expr, String> {
        let mut flips = 0;
        while self.word("not") {
            flips += 1;
        }
        let inner = self.compared()?;
        Ok(match flips {
            0 => inner,
            n if n % 2 == 1 => Expr::Not(inner.into()),
            _ => Expr::Not(Expr::Not(inner.into()).into()),
        })
    }

    fn compared(&mut self) -> Result<Expr, String> {
        let left = self.sum()?;
        for (symbol, op) in [
            ("==", Test::Eq),
            ("!=", Test::Ne),
            ("<=", Test::Le),
            (">=", Test::Ge),
            ("<", Test::Lt),
            (">", Test::Gt),
        ] {
            if !self.eat(symbol) {
                continue;
            }
            if let Some(Token::Text(text)) = self.tokens.get(self.at).cloned() {
                self.at += 1;
                let (Expr::Field(field, whose), Test::Eq | Test::Ne) = (left, op) else {
                    return Err(format!(
                        "Only a field can be compared with \"{text}\": write field.name == \"{text}\""
                    ));
                };
                return Ok(Expr::FieldIs(field, whose, text, op == Test::Eq));
            }
            return Ok(Expr::Test(op, left.into(), self.sum()?.into()));
        }
        Ok(left)
    }

    fn sum(&mut self) -> Result<Expr, String> {
        let mut left = self.product()?;
        loop {
            let op = if self.eat("+") {
                Math::Add
            } else if self.eat("-") {
                Math::Sub
            } else {
                return Ok(left);
            };
            left = Expr::Math(op, left.into(), self.product()?.into());
        }
    }

    fn product(&mut self) -> Result<Expr, String> {
        let mut left = self.signed()?;
        loop {
            let op = if self.eat("*") {
                Math::Mul
            } else if self.eat("/") {
                Math::Div
            } else if self.eat("%") {
                Math::Rem
            } else {
                return Ok(left);
            };
            left = Expr::Math(op, left.into(), self.signed()?.into());
        }
    }

    fn signed(&mut self) -> Result<Expr, String> {
        if self.eat("-") {
            return Ok(Expr::Neg(self.atom()?.into()));
        }
        self.atom()
    }

    fn atom(&mut self) -> Result<Expr, String> {
        let token = self
            .tokens
            .get(self.at)
            .cloned()
            .ok_or("The formula stops halfway: finish it")?;
        self.at += 1;
        match token {
            Token::Number(n) => Ok(Expr::Number(n)),
            Token::Symbol("(") => {
                let inner = self.either()?;
                self.need(")")?;
                Ok(inner)
            }
            Token::Name(name) => self.named(&name),
            other => Err(format!(
                "{} doesn't belong there: put a number or a name before it",
                spelled(&other)
            )),
        }
    }

    fn whose(&mut self) -> Result<Whose, String> {
        if !self.eat("@") {
            return Ok(Whose::Here);
        }
        match self.tokens.get(self.at).cloned() {
            Some(Token::Name(name)) => {
                self.at += 1;
                Whose::parse(&name)
            }
            _ => Err("Nothing follows the @: name a region, an entity or them".to_string()),
        }
    }

    fn arguments(&mut self) -> Result<Vec<Expr>, String> {
        self.need("(")?;
        let mut args = vec![self.either()?];
        while self.eat(",") {
            args.push(self.either()?);
        }
        self.need(")")?;
        Ok(args)
    }

    fn named(&mut self, name: &str) -> Result<Expr, String> {
        let simple = match name {
            "tick" => Some(Expr::Tick),
            "day" => Some(Expr::Day),
            "hour" => Some(Expr::Hour),
            "amount" => Some(Expr::Amount),
            "short" => Some(Expr::Short),
            "true" => Some(Expr::Number(1)),
            "false" => Some(Expr::Number(0)),
            _ => None,
        };
        if let Some(simple) = simple {
            return Ok(simple);
        }
        if let Some((sort, rest)) = name.split_once('.') {
            return match sort {
                "stock" => Ok(Expr::Stock(Id::parse(rest)?, self.whose()?)),
                "free" => Ok(Expr::Free(Id::parse(rest)?, self.whose()?)),
                "count" => Ok(Expr::Count(Id::parse(rest)?, self.whose()?)),
                "field" => Ok(Expr::Field(Id::parse(rest)?, self.whose()?)),
                "open" => Ok(Expr::RouteOpen(Id::parse(rest)?)),
                "known" => Ok(Expr::Known(Id::parse(rest)?)),
                "relation" => match self.whose()? {
                    other @ Whose::Named(_) => Ok(Expr::Relation(Id::parse(rest)?, other)),
                    _ => Err(format!(
                        "relation.{rest} needs somebody: write relation.{rest}@name"
                    )),
                },
                _ => Err(format!(
                    "\"{name}\" isn't something a formula can read: use stock., free., count., field., known., relation. or open."
                )),
            };
        }
        let args = if matches!(name, "min" | "max" | "chance" | "roll" | "successes") {
            self.arguments()?
        } else {
            return Err(format!(
                "\"{name}\" isn't something a formula can read: did you mean stock.{name} or field.{name}?"
            ));
        };
        let count = args.len();
        let mut args = args.into_iter().map(Box::new);
        let mut next = || args.next().expect("counted");
        match (name, count) {
            ("min", 2) => Ok(Expr::Math(Math::Min, next(), next())),
            ("max", 2) => Ok(Expr::Math(Math::Max, next(), next())),
            ("chance", 2) => Ok(Expr::Chance(next(), next())),
            ("roll", 1) => Ok(Expr::Roll(next())),
            ("successes", 3) => Ok(Expr::Successes(next(), next(), next())),
            _ => Err(format!(
                "{name} doesn't take {count} numbers: write {}",
                match name {
                    "chance" => "chance(1, 20)",
                    "roll" => "roll(6)",
                    "successes" => "successes(stock.deer, 1, 50)",
                    _ => "min(a, b) or max(a, b)",
                }
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(text: &str) -> i64 {
        fn run(e: &Expr) -> i64 {
            match e {
                Expr::Number(n) => *n,
                Expr::Neg(a) => -run(a),
                Expr::Not(a) => i64::from(run(a) == 0),
                Expr::Math(op, a, b) => math(*op, run(a), run(b)).unwrap(),
                Expr::Test(op, a, b) => i64::from(test(*op, run(a), run(b))),
                Expr::And(a, b) => i64::from(run(a) != 0 && run(b) != 0),
                Expr::Or(a, b) => i64::from(run(a) != 0 || run(b) != 0),
                other => panic!("{other:?}"),
            }
        }
        run(&parse(text).unwrap())
    }

    #[test]
    fn it_reads_the_usual_order() {
        assert_eq!(value("2 + 3 * 4"), 14);
        assert_eq!(value("(2 + 3) * 4 - 1"), 19);
        assert_eq!(value("10 - 3 - 2"), 5);
        assert_eq!(value("-7 / 2"), -4);
        assert_eq!(value("-7 % 2"), 1);
        assert_eq!(value("1 + 1 == 2 and not 3 < 2"), 1);
        assert_eq!(value("0 and 1 or 1"), 1);
        assert_eq!(value("min(3, max(1, 2)) * 1_000"), 2000);
    }

    #[test]
    fn names_say_whose() {
        assert_eq!(
            parse("stock.grain@river").unwrap(),
            Expr::Stock(
                Id::parse("grain").unwrap(),
                Whose::Named(Id::parse("river").unwrap())
            )
        );
        assert_eq!(
            parse("field.mood@them != \"Glum day\"").unwrap(),
            Expr::FieldIs(
                Id::parse("mood").unwrap(),
                Whose::Them,
                "Glum day".into(),
                false
            )
        );
    }

    #[test]
    fn mistakes_name_the_fix() {
        for (text, says) in [
            ("", "empty"),
            ("0.5", "whole numbers"),
            ("grain > 2", "stock.grain"),
            ("1 +", "finish it"),
            ("(1", "missing a \")\""),
            ("chance(1)", "chance(1, 20)"),
            ("1 2", "doesn't belong"),
            ("stock.grain == \"lots\"", "Only a field"),
            ("random()", "isn't something"),
            ("field.x@", "Nothing follows"),
            ("2 $ 3", "means nothing"),
        ] {
            let error = parse(text).unwrap_err();
            assert!(error.contains(says), "{text}: {error}");
            assert!(error.contains(": "), "{text}: {error}");
        }
        let deep = "(".repeat(40) + "1" + &")".repeat(40);
        assert!(parse(&deep).unwrap_err().contains("too deep"));
        assert_eq!(math(Math::Add, i64::MAX, 1), Err(MathFault::TooBig));
        assert_eq!(math(Math::Div, 1, 0), Err(MathFault::DivideByZero));
    }
}
