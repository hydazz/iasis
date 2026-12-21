"""Read KiCad STEP part references from XCAF instance names. A plain STEP import loses them.

The origin is the centre of the board underside. X increases to the right, Y toward
the rear and Z toward the components."""

from collections.abc import Iterator
from dataclasses import dataclass, field
from pathlib import Path

from build123d import BoundBox, Compound, Face, GeomType, Location, Solid, Vector
from build123d.topology.shape_core import Shape
from nanocct.IFSelect import IFSelect_RetDone
from nanocct.Interface import Interface_Static
from nanocct.NCollection import NCollection_Sequence__TDF_Label
from nanocct.STEPCAFControl import STEPCAFControl_Reader, STEPCAFControl_Writer
from nanocct.STEPControl import STEPControl_AsIs
from nanocct.TCollection import TCollection_AsciiString, TCollection_ExtendedString
from nanocct.TDataStd import TDataStd_Name
from nanocct.TDF import TDF_Label
from nanocct.TDocStd import TDocStd_Document
from nanocct.TopAbs import TopAbs_SHELL, TopAbs_SOLID
from nanocct.TopExp import TopExp_Explorer
from nanocct.TopLoc import TopLoc_Location
from nanocct.XCAFDoc import XCAFDoc_ColorType, XCAFDoc_DocumentTool, XCAFDoc_ShapeTool


@dataclass
class Board:
    body: Solid | Compound
    parts: dict[str, Compound]
    step: Path
    origin: Location  # STEP coordinates to board coordinates
    _boxes: dict[tuple[str, bool], BoundBox] = field(default_factory=dict, repr=False)

    @property
    def size(self) -> Vector:
        return self.body.bounding_box().size

    def outline(self) -> Face:
        """Outer face of the PCB underside, excluding holes."""
        bottom = min(self.body.faces().filter_by(GeomType.PLANE), key=lambda f: f.center().Z)
        return Face(bottom.outer_wire())

    def holes(self, diameter: float, tol: float = 0.02) -> list[Vector]:
        """Hole centres on the underside for the given finished diameter."""
        found: list[Vector] = []
        for face in self.body.faces().filter_by(GeomType.CYLINDER):
            radius, axis = face.radius, face.axis_of_rotation
            assert radius is not None and axis is not None
            if abs(radius * 2 - diameter) <= tol:
                c = axis.position
                c = Vector(c.X, c.Y, 0)
                if all((c - f).length > 0.01 for f in found):
                    found.append(c)
        return sorted(found, key=lambda v: (round(v.Y, 3), v.X))

    def box(self, ref: str, exact: bool = True) -> BoundBox:
        """Rough bounds include the whole part and can overestimate by 1.5 mm."""
        if (ref, exact) not in self._boxes:
            self._boxes[ref, exact] = self.parts[ref].bounding_box(optimal=exact)
        return self._boxes[ref, exact]


def load(step: Path) -> Board:
    _, tool = _read(step)
    found: dict[str, list[Shape]] = {}
    body = None
    for component in _children(tool, _first_root(tool)):
        solids = list(_solids(tool, component, TopLoc_Location()))
        # KiCad names component instances by reference and the unnamed PCB by product.
        if _name(_referred(tool, component)).endswith("_PCB"):
            body = solids[0]
        else:
            found.setdefault(_name(component), []).extend(solids)
    if not isinstance(body, Solid):
        raise TypeError(f"no solid board body in {step}")
    bb = body.bounding_box()
    origin = Location((-bb.center().X, -bb.center().Y, -bb.min.Z))
    parts = {}
    for ref, solids in found.items():
        parts[ref] = Compound([s.moved(origin) for s in solids])
        parts[ref].label = ref
    return Board(body.moved(origin), parts, step, origin)


def export_assembly(
    board: Board,
    extra: list[Shape],
    out: Path,
    attach: list[tuple[Path, Location]] | None = None,
) -> None:
    """Add shapes in board coordinates and attached boards in STEP coordinates.

    Keep the original STEP product definitions so repeated components share one shape."""
    doc, tool = _read(board.step)
    root = _first_root(tool)
    for step, location in attach or []:
        known = _roots(tool)
        reader = STEPCAFControl_Reader()
        if reader.ReadFile(str(step)) != IFSelect_RetDone or not reader.Transfer(doc):
            raise RuntimeError(f"cannot read {step}")
        for label in _roots(tool):
            if not any(label.IsEqual(k) for k in known):
                tool.AddComponent(root, label, location.wrapped)
    colors = XCAFDoc_DocumentTool.ColorTool_s(doc.Main())
    for shape in extra:
        # STEP styles belong to the part definition. Place its instance in the assembly.
        part = shape.moved(board.origin.inverse()).wrapped
        label = tool.AddShape(part.Located(TopLoc_Location()), False)
        TDataStd_Name.Set_s(label, TCollection_ExtendedString(shape.label))
        if shape.color is not None and shape.color.wrapped is not None:
            colors.SetColor(label, shape.color.wrapped, XCAFDoc_ColorType.XCAFDoc_ColorGen)
        tool.AddComponent(root, label, part.Location())
    tool.UpdateAssemblies()
    Interface_Static.SetIVal_s("write.surfacecurve.mode", 0)  # omit pcurves to halve file size
    writer = STEPCAFControl_Writer()
    writer.Transfer(doc, STEPControl_AsIs)
    if writer.Write(str(out)) != 1:
        raise RuntimeError(f"cannot write {out}")


def _read(step: Path) -> tuple[TDocStd_Document, XCAFDoc_ShapeTool]:
    doc = TDocStd_Document(TCollection_ExtendedString("XCAF"))
    reader = STEPCAFControl_Reader()
    if reader.ReadFile(str(step)) != IFSelect_RetDone or not reader.Transfer(doc):
        raise RuntimeError(f"cannot read {step}")
    return doc, XCAFDoc_DocumentTool.ShapeTool_s(doc.Main())


def _roots(tool: XCAFDoc_ShapeTool) -> list[TDF_Label]:
    roots = NCollection_Sequence__TDF_Label()
    tool.GetFreeShapes(roots)
    return [roots.Value(i) for i in range(1, roots.Length() + 1)]


def _first_root(tool: XCAFDoc_ShapeTool) -> TDF_Label:
    return _roots(tool)[0]


def _children(tool: XCAFDoc_ShapeTool, label: TDF_Label) -> list[TDF_Label]:
    seq = NCollection_Sequence__TDF_Label()
    tool.GetComponents_s(label, seq, False)
    return [seq.Value(i) for i in range(1, seq.Length() + 1)]


def _referred(tool: XCAFDoc_ShapeTool, label: TDF_Label) -> TDF_Label:
    product = TDF_Label()
    tool.GetReferredShape_s(label, product)
    return product


def _name(label: TDF_Label) -> str:
    found, attr = label.FindAttribute(TDataStd_Name.GetID_s())
    if found and isinstance(attr, TDataStd_Name):
        return TCollection_AsciiString(attr.Get()).ToCString()
    return ""


def _solids(tool: XCAFDoc_ShapeTool, label: TDF_Label, loc: TopLoc_Location) -> Iterator[Shape]:
    """Apply instance locations to each solid. Some models contain only shells."""
    if tool.IsReference_s(label):
        yield from _solids(tool, _referred(tool, label), loc.Multiplied(tool.GetLocation_s(label)))
    elif tool.IsAssembly_s(label):
        for child in _children(tool, label):
            yield from _solids(tool, child, loc)
    else:
        shape = XCAFDoc_ShapeTool.GetShape_s(label)
        for kind in (TopAbs_SOLID, TopAbs_SHELL):
            exp = TopExp_Explorer(shape, kind)
            found = exp.More()
            while exp.More():
                yield Shape.cast(exp.Current().Moved(loc))
                exp.Next()
            if found:
                return
