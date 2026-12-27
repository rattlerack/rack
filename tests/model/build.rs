//! Generates the Rust package of the Lean model in ../../formal with lungo's Rust code
//! generation: the model's modules of decisions are compiled and exported, their laws read for
//! their assurance records, and every decision rack mirrors must rest on a proved claim.

fn main() -> lungo_build::Result<()> {
    let mut build = lungo_build::configure().facade_namespace("Rack").deny_axioms(true);
    for module in ["Catalog", "Ledger", "ToolchainStore", "Project", "SelfUpdate", "Check", "Workspace", "Terminal", "Index", "Dependencies", "Recipe", "Proofs", "Platforms", "Editor", "Names", "Types", "Skills", "Run"] {
        build = build.root_module(format!("RackFormal.{module}")).assurance_module(format!("RackFormal.{module}Laws"));
    }
    for claim in [
        "Rack.Catalog.decide",
        "Rack.Catalog.step",
        "Rack.Catalog.usable",
        "Rack.Catalog.old",
        "Rack.Ledger.apply",
        "Rack.ToolchainStore.install",
        "Rack.ToolchainStore.remove",
        "Rack.ToolchainStore.setDefault",
        "Rack.Project.decideFresh",
        "Rack.Project.decideGenerated",
        "Rack.Project.wanted",
        "Rack.Workspace.decide",
        "Rack.Workspace.unpublished",
        "Rack.SelfUpdate.start",
        "Rack.SelfUpdate.tell",
        "Rack.SelfUpdate.decideUpdate",
        "Rack.Check.decidePart",
        "Rack.Check.decide",
        "Rack.Check.goesOn",
        "Rack.Check.say",
        "Rack.Terminal.canAsk",
        "Rack.Terminal.form",
        "Rack.Terminal.settle",
        "Rack.Terminal.colour",
        "Rack.Terminal.worthTelling",
        "Rack.Terminal.interrupt",
        "Rack.Terminal.outcome",
        "Rack.Index.plan",
        "Rack.Dependencies.asks",
        "Rack.Dependencies.reads",
        "Rack.Dependencies.label",
        "Rack.Recipe.take",
        "Rack.Recipe.next",
        "Rack.Proofs.reuse",
        "Rack.Proofs.decideRecord",
        "Rack.Proofs.decideImport",
        "Rack.Proofs.budget",
        "Rack.Proofs.kept",
        "Rack.Platforms.decide",
        "Rack.Platforms.fileUse",
        "Rack.Platforms.apply",
        "Rack.Editor.step",
        "Rack.Editor.shown",
        "Rack.Editor.panel",
        "Rack.Editor.start",
        "Rack.Names.nearer",
        "Rack.Names.beside",
        "Rack.Names.ifThere",
        "Rack.Names.imported",
        "Rack.Names.brought",
        "Rack.Names.told",
        "Rack.Names.there",
        "Rack.Names.eitherThere",
        "Rack.Types.shown",
        "Rack.Types.offered",
        "Rack.Types.whole",
        "Rack.Types.turn",
        "Rack.Types.step",
        "Rack.Types.asks",
        "Rack.Skills.file",
        "Rack.Skills.plan",
        "Rack.Run.decide",
    ] {
        build = build.require_claims(claim);
    }
    build.compile_lean("../../formal")
}
