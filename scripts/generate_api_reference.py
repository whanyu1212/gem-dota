"""Generate the docs site's API reference pages from src/gem.

The generator keeps each page's narrative Markdown (everything above
``## Generated API`` in ``<reference dir>/*.md``), removes the previously
generated section, and appends a fresh one from the source AST and docstrings.
It reads no installed package, so plain ``python`` runs it.

The output is site-neutral Markdown: docstring admonitions become ``::: kind``
callouts, entries are headed by their name in code (``### `name` ``), and each
links to its source on GitHub. The Astro site's Markdown plugins and reference
layout (``site/src/markdown/``, ``site/src/styles/prose.css``) rely on those
shapes.

Usage::

    python scripts/generate_api_reference.py [--reference-dir site/src/content/docs/reference]
"""

from __future__ import annotations

import argparse
import ast
import re
from collections.abc import Iterable
from dataclasses import dataclass
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_REFERENCE_DIR = REPO_ROOT / "site" / "src" / "content" / "docs" / "reference"
SRC_CODE_ROOT = REPO_ROOT / "src" / "gem"
GITHUB_SOURCE_PREFIX = "https://github.com/whanyu1212/gem-dota/blob/main/"

DIRECTIVE_RE = re.compile(r"^\s*:::\s*(gem\.[\w.]+)\s*$")
ADMONITION_RE = re.compile(r'^!!!\s+(\w+)(?:\s+"([^"]+)")?\s*$')
GENERATED_API_HEADING_RE = re.compile(r"^## Generated API\s*$", re.MULTILINE)
TARGET_HEADING_RE = re.compile(r"^##\s+`(gem\.[^`]+)`\s*$")
MODULE_TARGET_HEADING_RE = re.compile(r"^##\s+Module\s+`(gem\.[^`]+)`\s*$")

# Canonical API targets by reference page (relative to the reference folder).
TARGETS_BY_PAGE: dict[str, list[str]] = {
    "api.md": ["gem.api", "gem.results.state_export"],
    "analysis.md": [
        "gem.analysis.spatial",
        "gem.analysis.regions",
        "gem.analysis.combat",
        "gem.analysis.abilities",
        "gem.analysis.vision",
        "gem.analysis.visibility_index",
        "gem.analysis.formatting",
        "gem.analysis.farming",
        "gem.analysis.roshan",
        "gem.analysis.smoke",
        "gem.analysis.fight_positioning",
        "gem.analysis.fight_timeline",
        "gem.analysis.bundle",
    ],
    "batch.md": ["gem.replays.batch"],
    "catalog.md": [
        "gem.catalog.heroes",
        "gem.catalog.items",
        "gem.catalog.abilities",
        "gem.catalog.xp",
        "gem.catalog.leagues",
        "gem.catalog.map",
        "gem.catalog.resources",
    ],
    "combat_aggregator.md": ["gem.combat.aggregator"],
    "combatlog.md": ["gem.combat.log.CombatLogProcessor", "gem.combat.log.CombatLogEntry"],
    "constants.md": ["gem.constants"],
    "dataframes.md": ["gem.results.dataframes"],
    "entities.md": [
        "gem.state.entities.EntityOp",
        "gem.state.entities.Entity",
        "gem.state.entities.EntityManager",
    ],
    "field_decoder.md": [
        "gem.schema.field_decoder.find_decoder",
        "gem.schema.field_decoder.find_decoder_by_base_type",
        "gem.schema.field_decoder.QuantizedFloatDecoder",
    ],
    "field_state.md": [
        "gem.schema.field_reader.read_fields",
        "gem.schema.field_state.FieldState",
    ],
    "field_path.md": [
        "gem.schema.field_path.read_field_paths",
        "gem.schema.field_path.FieldPath",
        "gem.schema.field_path.FieldPathOp",
    ],
    "game_events.md": [
        "gem.state.game_events.GameEventManager",
        "gem.state.game_events.GameEvent",
        "gem.state.game_events.GameEventSchema",
    ],
    "assembly.md": ["gem.results.assembly"],
    "models.md": [
        "gem.results.models",
        "gem.results.state.StateConfig",
        "gem.results.state.GameState",
        "gem.results.perspective.TeamGameState",
        "gem.results.perspective.TeamHeroState",
        "gem.results.perspective.HeroVitals",
        "gem.results.team_combat.TeamCombatEvent",
        "gem.results.team_combat.EnemyItemKnowledge",
        "gem.results.team_entities.TeamEntityState",
        "gem.results.state.UnitState",
        "gem.results.state.CreepState",
        "gem.results.projectiles.ProjectileState",
        "gem.results.projectiles.LinearLaunch",
        "gem.results.projectiles.LinearFlight",
        "gem.results.projectiles.TrackingLaunch",
        "gem.results.projectiles.TrackingEstimate",
        "gem.results.projectiles.ProjectileDestroy",
        "gem.results.projectiles.ProjectileDodge",
        "gem.results.projectiles.ProjectileControlPoint",
        "gem.results.state.BuildingState",
        "gem.results.state.GlyphState",
        "gem.results.state.HeroState",
        "gem.results.state.ActiveModifier",
        "gem.results.state.Teleport",
        "gem.results.state.HeroFacing",
        "gem.results.state.Movement",
        "gem.results.state.HeroTimer",
        "gem.results.state.Cooldown",
        "gem.results.state.HeroInventory",
        "gem.results.state.InventoryItem",
        "gem.results.state.WardState",
        "gem.results.state.RuneState",
        "gem.results.state.CourierState",
        "gem.results.state.CourierInventory",
        "gem.results.state.CourierItem",
        "gem.state.game_clock",
        "gem.results.serialization",
    ],
    "parser.md": ["gem.parser.ReplayParser", "gem.errors"],
    "reader.md": ["gem.binary.reader.BitReader"],
    "sendtable.md": [
        "gem.schema.sendtable.parse_send_tables",
        "gem.schema.sendtable.Serializer",
        "gem.schema.sendtable.Field",
        "gem.schema.sendtable.FieldType",
    ],
    "stream.md": [
        "gem.binary.stream.DemoStream",
        "gem.binary.stream.OuterMessage",
        "gem.binary.packet.read_inner_messages",
    ],
    "string_table.md": [
        "gem.state.string_table.StringTables",
        "gem.state.string_table.StringTable",
        "gem.state.string_table.StringTableItem",
        "gem.state.string_table.parse_string_table",
        "gem.state.string_table.handle_create",
        "gem.state.string_table.handle_update",
    ],
    "extractors/courier.md": ["gem.extractors.courier"],
    "extractors/draft.md": ["gem.extractors.draft"],
    "extractors/lane.md": ["gem.extractors.lane"],
    "extractors/neutral_camps.md": ["gem.extractors.neutral_camps"],
    "extractors/objectives.md": ["gem.extractors.objectives"],
    "extractors/players.md": ["gem.extractors.players"],
    "extractors/runes.md": ["gem.extractors.runes"],
    "extractors/fights.md": ["gem.extractors.fights"],
    "extractors/wards.md": ["gem.extractors.wards"],
}


@dataclass
class ModuleContext:
    module_name: str
    file_path: Path
    source: str
    tree: ast.Module


MODULE_CACHE: dict[str, ModuleContext] = {}


def _module_to_file(module_name: str) -> Path | None:
    if not module_name.startswith("gem"):
        return None
    parts = module_name.split(".")[1:]
    if not parts:
        path = SRC_CODE_ROOT / "__init__.py"
        return path if path.exists() else None
    py_path = SRC_CODE_ROOT.joinpath(*parts).with_suffix(".py")
    if py_path.exists():
        return py_path
    init_path = SRC_CODE_ROOT.joinpath(*parts) / "__init__.py"
    if init_path.exists():
        return init_path
    return None


def _resolve_object_path(path: str) -> tuple[ModuleContext, list[str]]:
    parts = path.split(".")
    if parts[0] != "gem":
        raise ValueError(f"Unsupported directive target: {path}")

    for i in range(len(parts), 0, -1):
        module_name = ".".join(parts[:i])
        module_file = _module_to_file(module_name)
        if module_file is None:
            continue

        context = MODULE_CACHE.get(module_name)
        if context is None:
            source = module_file.read_text(encoding="utf-8")
            tree = ast.parse(source)
            context = ModuleContext(
                module_name=module_name, file_path=module_file, source=source, tree=tree
            )
            MODULE_CACHE[module_name] = context

        remainder = parts[i:]
        return context, remainder

    raise ValueError(f"Could not resolve module for directive target: {path}")


def _current_import_package(context: ModuleContext) -> str:
    if context.file_path.name == "__init__.py":
        return context.module_name
    return context.module_name.rsplit(".", 1)[0]


def _resolve_import_module(context: ModuleContext, module: str | None, level: int) -> str | None:
    if level == 0:
        return module

    base_parts = _current_import_package(context).split(".")
    if level > 1:
        base_parts = base_parts[: -(level - 1)]

    if module:
        base_parts.extend(module.split("."))
    return ".".join(part for part in base_parts if part)


def _resolve_reexport_target(context: ModuleContext, name: str) -> str | None:
    for node in context.tree.body:
        if not isinstance(node, ast.ImportFrom):
            continue

        module_name = _resolve_import_module(context, node.module, node.level)
        if module_name is None:
            continue

        for alias in node.names:
            exported_name = alias.asname or alias.name
            if exported_name == name and alias.name != "*":
                return f"{module_name}.{alias.name}"
    return None


def _first_paragraph(doc: str | None) -> str:
    if not doc:
        return "No docstring available."
    text = doc.strip()
    if not text:
        return "No docstring available."
    first = text.split("\n\n", 1)[0].strip().replace("\n", " ")
    if len(first) > 650:
        return first[:647].rstrip() + "..."
    return first


def _expr(node: ast.AST | None) -> str:
    if node is None:
        return ""
    return ast.unparse(node)


def _format_args(args: ast.arguments) -> str:
    rendered: list[str] = []

    pos = list(args.posonlyargs) + list(args.args)
    defaults: list[ast.AST | None] = [None] * (len(pos) - len(args.defaults)) + list(args.defaults)

    for idx, (arg, default) in enumerate(zip(pos, defaults, strict=True)):
        part = arg.arg
        if arg.annotation is not None:
            part += f": {_expr(arg.annotation)}"
        if default is not None:
            part += f" = {_expr(default)}"
        rendered.append(part)
        if args.posonlyargs and idx == len(args.posonlyargs) - 1:
            rendered.append("/")

    if args.vararg is not None:
        var = f"*{args.vararg.arg}"
        if args.vararg.annotation is not None:
            var += f": {_expr(args.vararg.annotation)}"
        rendered.append(var)
    elif args.kwonlyargs:
        rendered.append("*")

    for kwarg, default in zip(args.kwonlyargs, args.kw_defaults, strict=True):
        part = kwarg.arg
        if kwarg.annotation is not None:
            part += f": {_expr(kwarg.annotation)}"
        if default is not None:
            part += f" = {_expr(default)}"
        rendered.append(part)

    if args.kwarg is not None:
        kw = f"**{args.kwarg.arg}"
        if args.kwarg.annotation is not None:
            kw += f": {_expr(args.kwarg.annotation)}"
        rendered.append(kw)

    return ", ".join(rendered)


def _func_signature(
    node: ast.FunctionDef | ast.AsyncFunctionDef, class_name: str | None = None
) -> str:
    args = _format_args(node.args)
    name = f"{class_name}.{node.name}" if class_name else node.name
    ret = f" -> {_expr(node.returns)}" if node.returns is not None else ""
    prefix = "async def" if isinstance(node, ast.AsyncFunctionDef) else "def"
    return f"{prefix} {name}({args}){ret}"


def _class_signature(node: ast.ClassDef) -> str:
    visible_bases = [
        _expr(base)
        for base in node.bases
        if not (isinstance(base, ast.Name) and base.id.startswith("_"))
    ]
    if visible_bases:
        return f"class {node.name}({', '.join(visible_bases)})"
    return f"class {node.name}"


def _gh_link(path: Path, lineno: int) -> str:
    rel = path.relative_to(REPO_ROOT).as_posix()
    return f"{GITHUB_SOURCE_PREFIX}{rel}#L{lineno}"


def _top_level_functions(tree: ast.Module) -> list[ast.FunctionDef | ast.AsyncFunctionDef]:
    out: list[ast.FunctionDef | ast.AsyncFunctionDef] = []
    for node in tree.body:
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)) and not node.name.startswith(
            "_"
        ):
            out.append(node)
    return out


def _top_level_classes(tree: ast.Module) -> list[ast.ClassDef]:
    out: list[ast.ClassDef] = []
    for node in tree.body:
        if isinstance(node, ast.ClassDef) and not node.name.startswith("_"):
            out.append(node)
    return out


def _find_class(tree: ast.Module, class_name: str) -> ast.ClassDef | None:
    for node in tree.body:
        if isinstance(node, ast.ClassDef) and node.name == class_name:
            return node
    return None


def _find_function(
    tree: ast.Module, func_name: str
) -> ast.FunctionDef | ast.AsyncFunctionDef | None:
    for node in tree.body:
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)) and node.name == func_name:
            return node
    return None


def _resolve_base_class(
    base: ast.AST, context: ModuleContext
) -> tuple[ast.ClassDef, ModuleContext] | None:
    if not isinstance(base, ast.Name):
        return None
    local = _find_class(context.tree, base.id)
    if local is not None:
        return local, context
    reexport = _resolve_reexport_target(context, base.id)
    if reexport is None or not reexport.startswith("gem."):
        return None
    base_ctx, remainder = _resolve_object_path(reexport)
    if len(remainder) != 1:
        return None
    base_cls = _find_class(base_ctx.tree, remainder[0])
    if base_cls is None:
        return None
    return base_cls, base_ctx


def _iter_class_hierarchy(
    cls: ast.ClassDef,
    context: ModuleContext,
    seen: set[tuple[str, str]] | None = None,
) -> list[tuple[ast.ClassDef, ModuleContext]]:
    seen = set() if seen is None else seen
    key = (context.module_name, cls.name)
    if key in seen:
        return []
    seen.add(key)
    out = [(cls, context)]
    for base in cls.bases:
        resolved = _resolve_base_class(base, context)
        if resolved is not None:
            base_cls, base_ctx = resolved
            out.extend(_iter_class_hierarchy(base_cls, base_ctx, seen))
    return out


def _public_methods(
    cls: ast.ClassDef, context: ModuleContext
) -> list[tuple[ast.FunctionDef | ast.AsyncFunctionDef, ModuleContext]]:
    methods: list[tuple[ast.FunctionDef | ast.AsyncFunctionDef, ModuleContext]] = []
    seen_names: set[str] = set()
    for cur_cls, cur_ctx in _iter_class_hierarchy(cls, context):
        for node in cur_cls.body:
            if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
                # The implementation carries the full signature and docstring.
                if _is_property(node) or any(
                    isinstance(d, ast.Name) and d.id == "overload" for d in node.decorator_list
                ):
                    continue
                if node.name == "__init__" and ast.get_docstring(node, clean=True) is None:
                    continue
                if node.name.startswith("_") or node.name in seen_names:
                    continue
                seen_names.add(node.name)
                methods.append((node, cur_ctx))
    return methods


def _properties(
    cls: ast.ClassDef, context: ModuleContext
) -> list[tuple[ast.FunctionDef | ast.AsyncFunctionDef, ModuleContext]]:
    props: list[tuple[ast.FunctionDef | ast.AsyncFunctionDef, ModuleContext]] = []
    seen_names: set[str] = set()
    for cur_cls, cur_ctx in _iter_class_hierarchy(cls, context):
        for node in cur_cls.body:
            if (
                isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef))
                and _is_property(node)
                and not node.name.startswith("_")
                and node.name not in seen_names
            ):
                seen_names.add(node.name)
                props.append((node, cur_ctx))
    return props


def _is_property(node: ast.FunctionDef | ast.AsyncFunctionDef) -> bool:
    return any(isinstance(deco, ast.Name) and deco.id == "property" for deco in node.decorator_list)


def _is_dataclass(cls: ast.ClassDef) -> bool:
    for deco in cls.decorator_list:
        if isinstance(deco, ast.Name) and deco.id == "dataclass":
            return True
        if (
            isinstance(deco, ast.Call)
            and isinstance(deco.func, ast.Name)
            and deco.func.id == "dataclass"
        ):
            return True
    return False


def _compact_expr(node: ast.AST | None) -> str:
    if node is None:
        return ""
    if isinstance(node, ast.Call) and isinstance(node.func, ast.Name) and node.func.id == "field":
        return "field(...)"
    text = _expr(node)
    if len(text) > 80:
        return text[:77].rstrip() + "..."
    return text


def _dataclass_fields(cls: ast.ClassDef) -> list[tuple[str, str, str]]:
    fields: list[tuple[str, str, str]] = []
    for node in cls.body:
        if isinstance(node, ast.AnnAssign) and isinstance(node.target, ast.Name):
            if node.target.id.startswith("_"):
                continue
            name = node.target.id
            ann = _expr(node.annotation) if node.annotation is not None else ""
            default = _compact_expr(node.value) if node.value is not None else ""
            fields.append((name, ann, default))
    return fields


def _render_function(
    func: ast.FunctionDef | ast.AsyncFunctionDef, context: ModuleContext
) -> list[str]:
    sig = _func_signature(func)
    doc = _first_paragraph(ast.get_docstring(func, clean=True))
    source = _gh_link(context.file_path, func.lineno)

    return [
        f"### `{func.name}`",
        "",
        "```python",
        sig,
        "```",
        "",
        doc,
        "",
        f"Source: [{context.file_path.relative_to(REPO_ROOT)}:{func.lineno}]({source})",
        "",
    ]


def _render_class(cls: ast.ClassDef, context: ModuleContext) -> list[str]:
    sig = _class_signature(cls)
    doc = _first_paragraph(ast.get_docstring(cls, clean=True))
    source = _gh_link(context.file_path, cls.lineno)

    out = [
        f"### `{cls.name}`",
        "",
        "```python",
        sig,
        "```",
        "",
        doc,
        "",
        f"Source: [{context.file_path.relative_to(REPO_ROOT)}:{cls.lineno}]({source})",
        "",
    ]

    if _is_dataclass(cls):
        fields = _dataclass_fields(cls)
        if fields:
            out.append("#### Dataclass fields")
            out.append("")
            out.append("| Name | Type | Default |")
            out.append("|---|---|---|")
            for name, ann, default in fields:
                # Escape pipes so union types (``int | None``) do not split the
                # markdown table into extra columns. The cells are wrapped in
                # inline code, where ``\|`` renders as a literal pipe.
                ann_text = (ann or "-").replace("|", "\\|")
                default_text = (default or "-").replace("|", "\\|")
                out.append(f"| `{name}` | `{ann_text}` | `{default_text}` |")
            out.append("")

    properties = _properties(cls, context)
    if properties:
        out.append("#### Properties")
        out.append("")
        for prop, prop_ctx in properties:
            prop_sig = _func_signature(prop, cls.name)
            prop_doc = _first_paragraph(ast.get_docstring(prop, clean=True))
            prop_source = _gh_link(prop_ctx.file_path, prop.lineno)
            out.extend(
                [
                    f"##### `{prop.name}`",
                    "",
                    f"Signature: `{prop_sig}`",
                    "",
                    prop_doc,
                    "",
                    f"Source: [{prop_ctx.file_path.relative_to(REPO_ROOT)}:{prop.lineno}]({prop_source})",
                    "",
                ]
            )

    methods = _public_methods(cls, context)
    if methods:
        out.append("#### Methods")
        out.append("")
        for method, method_ctx in methods:
            method_sig = _func_signature(method, cls.name)
            method_doc = _first_paragraph(ast.get_docstring(method, clean=True))
            method_source = _gh_link(method_ctx.file_path, method.lineno)
            out.extend(
                [
                    f"##### `{method.name}`",
                    "",
                    f"Signature: `{method_sig}`",
                    "",
                    method_doc,
                    "",
                    f"Source: [{method_ctx.file_path.relative_to(REPO_ROOT)}:{method.lineno}]({method_source})",
                    "",
                ]
            )

    return out


def _render_module(context: ModuleContext) -> list[str]:
    module_doc = _first_paragraph(ast.get_docstring(context.tree, clean=True))
    source = _gh_link(context.file_path, 1)

    out = [
        f"## Module `{context.module_name}`",
        "",
        module_doc,
        "",
        f"Source: [{context.file_path.relative_to(REPO_ROOT)}]({source})",
        "",
    ]

    functions = _top_level_functions(context.tree)
    classes = _top_level_classes(context.tree)

    if functions:
        out.append("### Top-level functions")
        out.append("")
        for func in functions:
            out.extend(_render_function(func, context))

    if classes:
        out.append("### Top-level classes")
        out.append("")
        for cls in classes:
            out.extend(_render_class(cls, context))

    if not functions and not classes:
        out.extend(["No public top-level classes or functions found.", ""])

    return out


def _render_target(
    target: str,
    *,
    display_target: str | None = None,
    visited: set[str] | None = None,
) -> list[str]:
    display = display_target or target
    visited = set() if visited is None else visited
    if target in visited:
        return [f"## `{display}`", "", "Unable to resolve this symbol from source.", ""]
    visited.add(target)

    context, remainder = _resolve_object_path(target)
    if not remainder:
        return _render_module(context)

    # Class or function under module.
    if len(remainder) == 1:
        name = remainder[0]
        cls = _find_class(context.tree, name)
        if cls is not None:
            return [f"## `{display}`", ""] + _render_class(cls, context)

        func = _find_function(context.tree, name)
        if func is not None:
            return [f"## `{display}`", ""] + _render_function(func, context)

        reexport_target = _resolve_reexport_target(context, name)
        if reexport_target is not None:
            return _render_target(
                reexport_target,
                display_target=display,
                visited=visited,
            )

        return [f"## `{display}`", "", "Unable to resolve this symbol from source.", ""]

    # Class method path.
    if len(remainder) == 2:
        cls_name, meth_name = remainder
        cls = _find_class(context.tree, cls_name)
        if cls is None:
            return [f"## `{display}`", "", "Unable to resolve class for this symbol.", ""]

        method = None
        for node in cls.body:
            if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)) and node.name == meth_name:
                method = node
                break
        if method is None:
            return [f"## `{display}`", "", "Unable to resolve method for this symbol.", ""]

        sig = _func_signature(method, cls_name)
        doc = _first_paragraph(ast.get_docstring(method, clean=True))
        source = _gh_link(context.file_path, method.lineno)
        return [
            f"## `{display}`",
            "",
            "```python",
            sig,
            "```",
            "",
            doc,
            "",
            f"Source: [{context.file_path.relative_to(REPO_ROOT)}:{method.lineno}]({source})",
            "",
        ]

    return [f"## `{display}`", "", "Unsupported symbol depth for generator.", ""]


def _convert_admonitions(lines: list[str]) -> list[str]:
    out: list[str] = []
    i = 0
    while i < len(lines):
        line = lines[i]
        match = ADMONITION_RE.match(line)
        if not match:
            out.append(line)
            i += 1
            continue

        kind = match.group(1).lower()
        if kind == "note":
            kind = "info"
        title = match.group(2)

        head = f"::: {kind}"
        if title:
            head += f" {title}"
        out.append(head)

        i += 1
        body: list[str] = []
        while i < len(lines):
            cur = lines[i]
            if cur.startswith("    "):
                body.append(cur[4:])
                i += 1
                continue
            if cur.startswith("\t"):
                body.append(cur[1:])
                i += 1
                continue
            if cur == "":
                body.append("")
                i += 1
                continue
            break

        while body and body[-1] == "":
            body.pop()

        out.extend(body)
        out.append(":::")
        out.append("")

    return out


def _strip_generated_api(md_text: str) -> str:
    match = GENERATED_API_HEADING_RE.search(md_text)
    if match is None:
        return md_text
    return md_text[: match.start()]


def _infer_targets_from_generated(md_text: str) -> list[str]:
    targets: list[str] = []
    for line in md_text.replace("\r\n", "\n").replace("\r", "\n").split("\n"):
        line = line.strip()
        match = TARGET_HEADING_RE.match(line) or MODULE_TARGET_HEADING_RE.match(line)
        if match:
            target = match.group(1).strip()
            if target not in targets:
                targets.append(target)
    return targets


def _clean_source_markdown(md_text: str) -> tuple[str, list[str]]:
    lines = _strip_generated_api(md_text).replace("\r\n", "\n").replace("\r", "\n").split("\n")
    directives: list[str] = []
    kept: list[str] = []

    for line in lines:
        m = DIRECTIVE_RE.match(line)
        if m:
            directives.append(m.group(1))
            continue
        kept.append(line)

    kept = _convert_admonitions(kept)
    text = "\n".join(kept).rstrip() + "\n"
    return text, directives


def _iter_reference_pages(reference_dir: Path) -> Iterable[Path]:
    yield from sorted(reference_dir.rglob("*.md"))


def generate(reference_dir: Path = DEFAULT_REFERENCE_DIR) -> int:
    """Regenerate the API section of every reference page in place.

    Args:
        reference_dir: Folder of reference pages (``site/src/content/docs/reference`` by default).

    Returns:
        The number of pages written.
    """
    written = 0
    for page in _iter_reference_pages(reference_dir):
        rel = page.relative_to(reference_dir)

        source_md = page.read_text(encoding="utf-8")
        static_md, directives = _clean_source_markdown(source_md)
        rel_key = rel.as_posix()
        if not directives:
            directives = TARGETS_BY_PAGE.get(rel_key, _infer_targets_from_generated(source_md))

        static_clean = static_md.rstrip()
        out_lines: list[str] = [static_clean, ""]
        if directives:
            if not static_clean.endswith("---"):
                out_lines.extend(["---", ""])
            out_lines.extend(["## Generated API", ""])
            for directive in directives:
                out_lines.extend(_render_target(directive))

        text = "\n".join(line for line in out_lines).rstrip() + "\n"
        page.write_text(text, encoding="utf-8")
        written += 1

    return written


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument(
        "--reference-dir",
        type=Path,
        default=DEFAULT_REFERENCE_DIR,
        help="folder of reference pages to update in place (default: site/src/content/docs/reference)",
    )
    args = parser.parse_args(argv)
    written = generate(args.reference_dir)
    print(f"Generated {written} reference pages in {args.reference_dir}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
