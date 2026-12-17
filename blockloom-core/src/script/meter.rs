//! A work budget for script modules that run as the browser's own
//! WebAssembly, where nothing can stop a call from outside.
//!
//! [`instrument`] adds an exported, mutable `i64` global
//! ([`abi::WASM_FUEL`]) and, at the start of every function and every pass
//! of every loop, takes that stretch's instruction count off it, trapping
//! with `unreachable` once it goes below zero. Straight-line code can't run
//! long without passing one of those points, so a call can do at most about
//! its budget's worth of instructions. The count is the one the desktop
//! sandbox's fuel uses (an instruction each), so one budget means the same
//! work on both.
//!
//! The global starts at `i64::MAX`, so a host that never fills it (the
//! desktop sandbox, which has its own fuel) runs the module as before.

use super::abi;
use wasm_encoder::reencode::{Error, Reencode, utils};
use wasm_encoder::{BlockType, ConstExpr, ExportKind, GlobalType, Instruction, ValType};
use wasmparser::{ExternalKind, Operator, Parser, Payload, TypeRef};

/// `bytes` with the work budget added, or unchanged if it already has one.
pub fn instrument(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut imported = 0u32;
    let mut defined = None;
    for payload in Parser::new(0).parse_all(bytes) {
        match payload.map_err(|e| format!("not a wasm module: {e}"))? {
            Payload::ImportSection(section) => {
                for import in section.into_imports() {
                    let import = import.map_err(|e| e.to_string())?;
                    if matches!(import.ty, TypeRef::Global(_)) {
                        imported += 1;
                    }
                }
            }
            Payload::GlobalSection(section) => defined = Some(section.count()),
            Payload::ExportSection(section) => {
                for export in section {
                    let export = export.map_err(|e| e.to_string())?;
                    if export.name == abi::WASM_FUEL && export.kind == ExternalKind::Global {
                        return Ok(bytes.to_vec());
                    }
                }
            }
            _ => {}
        }
    }
    let defined = defined.ok_or("the module has no globals, so it can't carry a work budget")?;
    let mut meter = Meter {
        fuel: imported + defined,
    };
    let mut module = wasm_encoder::Module::new();
    meter
        .parse_core_module(&mut module, Parser::new(0), bytes)
        .map_err(|e| format!("couldn't add a work budget: {e:?}"))?;
    Ok(module.finish())
}

struct Meter {
    /// Index of the budget global.
    fuel: u32,
}

impl Meter {
    fn charge(&self, cost: u64, out: &mut wasm_encoder::Function) {
        let cost = i64::try_from(cost).unwrap_or(i64::MAX);
        for instruction in [
            Instruction::GlobalGet(self.fuel),
            Instruction::I64Const(cost),
            Instruction::I64Sub,
            Instruction::GlobalSet(self.fuel),
            Instruction::GlobalGet(self.fuel),
            Instruction::I64Const(0),
            Instruction::I64LtS,
            Instruction::If(BlockType::Empty),
            Instruction::Unreachable,
            Instruction::End,
        ] {
            out.instruction(&instruction);
        }
    }
}

impl Reencode for Meter {
    type Error = std::convert::Infallible;

    fn parse_global_section(
        &mut self,
        globals: &mut wasm_encoder::GlobalSection,
        section: wasmparser::GlobalSectionReader<'_>,
    ) -> Result<(), Error<Self::Error>> {
        utils::parse_global_section(self, globals, section)?;
        globals.global(
            GlobalType {
                val_type: ValType::I64,
                mutable: true,
                shared: false,
            },
            &ConstExpr::i64_const(i64::MAX),
        );
        Ok(())
    }

    fn parse_export_section(
        &mut self,
        exports: &mut wasm_encoder::ExportSection,
        section: wasmparser::ExportSectionReader<'_>,
    ) -> Result<(), Error<Self::Error>> {
        utils::parse_export_section(self, exports, section)?;
        exports.export(abi::WASM_FUEL, ExportKind::Global, self.fuel);
        Ok(())
    }

    fn parse_function_body(
        &mut self,
        code: &mut wasm_encoder::CodeSection,
        func: wasmparser::FunctionBody<'_>,
    ) -> Result<(), Error<Self::Error>> {
        let mut out = self.new_function_with_parsed_locals(&func)?;
        let mut instructions = Vec::new();
        // Where each charge goes (after that many instructions) and the open
        // blocks, each knowing which charge pays for what runs inside it.
        let mut charges: Vec<(usize, u64)> = vec![(0, 0)];
        let mut blocks: Vec<usize> = vec![0];
        let mut reader = func.get_operators_reader()?;
        while !reader.eof() {
            let operator = reader.read()?;
            let paying = *blocks.last().unwrap_or(&0);
            charges[paying].1 += 1;
            match operator {
                Operator::Loop { .. } => {
                    charges.push((instructions.len() + 1, 0));
                    blocks.push(charges.len() - 1);
                }
                Operator::Block { .. }
                | Operator::If { .. }
                | Operator::Try { .. }
                | Operator::TryTable { .. } => blocks.push(paying),
                Operator::End | Operator::Delegate { .. } => {
                    blocks.pop();
                }
                _ => {}
            }
            instructions.push(self.instruction(operator)?);
        }
        let mut next = charges.iter().peekable();
        for (at, instruction) in instructions.iter().enumerate() {
            while let Some((_, cost)) = next.next_if(|(where_, _)| *where_ == at) {
                self.charge(*cost, &mut out);
            }
            out.instruction(instruction);
        }
        code.function(&out);
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A module whose `spin` export loops `n` times and whose `work` export
    /// runs straight through.
    pub(crate) fn looping() -> Vec<u8> {
        use wasm_encoder::*;
        let mut module = Module::new();
        let mut types = TypeSection::new();
        types.ty().function([ValType::I32], []);
        types.ty().function([], [ValType::I32]);
        module.section(&types);
        let mut functions = FunctionSection::new();
        functions.function(0);
        functions.function(1);
        module.section(&functions);
        let mut globals = GlobalSection::new();
        globals.global(
            GlobalType {
                val_type: ValType::I32,
                mutable: true,
                shared: false,
            },
            &ConstExpr::i32_const(0),
        );
        module.section(&globals);
        let mut exports = ExportSection::new();
        exports.export("spin", ExportKind::Func, 0);
        exports.export("work", ExportKind::Func, 1);
        module.section(&exports);
        let mut code = CodeSection::new();
        let mut spin = Function::new([]);
        for instruction in [
            Instruction::Loop(BlockType::Empty),
            Instruction::LocalGet(0),
            Instruction::I32Const(1),
            Instruction::I32Sub,
            Instruction::LocalSet(0),
            Instruction::LocalGet(0),
            Instruction::I32Const(0),
            Instruction::I32GtS,
            Instruction::BrIf(0),
            Instruction::End,
            Instruction::End,
        ] {
            spin.instruction(&instruction);
        }
        code.function(&spin);
        let mut work = Function::new([]);
        for instruction in [
            Instruction::I32Const(1),
            Instruction::I32Const(2),
            Instruction::I32Add,
            Instruction::End,
        ] {
            work.instruction(&instruction);
        }
        code.function(&work);
        module.section(&code);
        module.finish()
    }

    #[test]
    fn the_metered_module_validates_and_exports_its_budget() {
        let metered = instrument(&looping()).unwrap();
        wasmparser::Validator::new().validate_all(&metered).unwrap();
        let exports: Vec<_> = Parser::new(0)
            .parse_all(&metered)
            .filter_map(|payload| match payload.unwrap() {
                Payload::ExportSection(section) => Some(
                    section
                        .into_iter()
                        .map(|export| export.unwrap().name.to_string())
                        .collect::<Vec<_>>(),
                ),
                _ => None,
            })
            .flatten()
            .collect();
        assert_eq!(exports, ["spin", "work", abi::WASM_FUEL]);
        assert_eq!(
            instrument(&metered).unwrap(),
            metered,
            "metering twice is a no-op"
        );
    }

    #[test]
    fn each_loop_pass_and_call_is_charged_its_instructions() {
        let metered = instrument(&looping()).unwrap();
        let mut costs = Vec::new();
        for payload in Parser::new(0).parse_all(&metered) {
            if let Payload::CodeSectionEntry(body) = payload.unwrap() {
                let mut charged = Vec::new();
                let mut reader = body.get_operators_reader().unwrap();
                let mut previous = None;
                while !reader.eof() {
                    let operator = reader.read().unwrap();
                    if let (Some(Operator::I64Const { value }), Operator::I64Sub) =
                        (&previous, &operator)
                    {
                        charged.push(*value);
                    }
                    previous = Some(operator);
                }
                costs.push(charged);
            }
        }
        // spin: the loop and the final end run once (2), each pass runs
        // nine. work: three and its end.
        assert_eq!(costs, [vec![2, 9], vec![4]]);
    }
}
