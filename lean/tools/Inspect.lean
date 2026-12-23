import Lean

open Lean

/- Read compiled modules without executing their extensions. The independent checker
   needs the exact transitive import set, including both companions of each split
   module. Use Lean's own resolver and axiom collector, not a scan of source text. -/
private def inspect (mod decl : Name) : IO Unit := do
  let env ← importModules #[{ module := mod }] {}
  unless env.find? decl matches some (.thmInfo _) do
    throw <| IO.userError s!"missing theorem {decl}"
  let some idx := env.getModuleIdxFor? decl
    | throw <| IO.userError s!"no owner for {decl}"
  unless env.header.moduleNames[idx.toNat]! == mod do
    throw <| IO.userError s!"{decl} was imported from a different module"
  let axioms ← Core.CoreM.toIO' (collectAxioms decl)
    { fileName := "<admission>", fileMap := default } { env }
  let mut closure := #[]
  for name in env.header.moduleNames, data in env.header.moduleData do
    let path ← findOLean name
    closure := closure.push <| Json.mkObj [
      ("module", toJson name.toString), ("path", toJson path.toString),
      ("split", toJson data.isModule)]
  IO.println <| Json.compress <| Json.mkObj [
    ("theorem", toJson decl.toString), ("axioms", toJson (axioms.map Name.toString)),
    ("closure", Json.arr closure)]

/- Produce a well-formed .olean with a false statement and the *original proof*.
   Byte corruption alone would only exercise the decoder. The port module is a
   single-part module, unlike the split Mathlib modules in its import closure. -/
private def tamper (src twin dst : System.FilePath) : IO Unit := do
  let (data, _) ← readModuleData src
  if data.isModule || (← dst.pathExists) then
    throw <| IO.userError "expected a single input part and a fresh output path"
  let some idx := data.constNames.idxOf? `gear_power_balance
    | throw <| IO.userError "missing gear_power_balance"
  let .thmInfo info := data.constants[idx]!
    | throw <| IO.userError "gear_power_balance is not a theorem"
  let changed := info.type.replace fun e =>
    if e.isAppOfArity ``Neg.neg 3 then some e.appArg! else none
  if changed == info.type then
    throw <| IO.userError "port theorem has no negated effort"
  let (other, _) ← readModuleData twin
  let some alt := other.constNames.idxOf? `gear_power_balance
    | throw <| IO.userError "missing sign-mutated reference"
  unless changed == other.constants[alt]!.type do
    throw <| IO.userError "mutation did not produce the wrong-sign statement"
  let constants := data.constants.set! idx (.thmInfo { info with type := changed })
  saveModuleData dst `Frob.Admission.Port { data with constants }

def main (args : List String) : IO Unit := do
  initSearchPath (← findSysroot)
  match args with
  | ["inspect", mod, decl] => inspect mod.toName decl.toName
  | ["tamper", src, twin, dst] => tamper src twin dst
  | _ => throw <| IO.userError "expected inspect MODULE THEOREM or tamper SRC TWIN DST"
