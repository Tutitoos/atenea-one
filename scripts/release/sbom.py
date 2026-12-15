#!/usr/bin/env python3
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
"""Inventario CycloneDX 1.5 de fuentes y filesystem local, sin red."""
import argparse
import base64
import hashlib
import json
import re
import subprocess
import tarfile
import tempfile
import tomllib
from pathlib import Path


def component(name, version, ref, **extra):
    return {"type": "library", "name": name, "version": version, "bom-ref": ref, **extra}


def validate(bom):
    assert bom["bomFormat"] == "CycloneDX" and bom["specVersion"] == "1.5"
    assert bom["version"] == 1
    refs = {c["bom-ref"] for c in bom["components"]}
    assert len(refs) == len(bom["components"])
    for c in bom["components"]:
        assert c["type"] in ("library", "application", "file")
        assert c["name"] and c["version"] and c["bom-ref"]
        for h in c.get("hashes", []):
            lengths = {"SHA-256": 64, "SHA-512": 128}
            assert len(h["content"]) == lengths[h["alg"]]
            int(h["content"], 16)
    for dep in bom["dependencies"]:
        assert dep["ref"] in refs and set(dep["dependsOn"]) <= refs
    assert bom["metadata"]["component"]["version"]


def production(data, roots):
    """Ids alcanzables desde `roots` (nombres de miembros del workspace) sin aristas solo de desarrollo."""
    nodes = {n["id"]: n for n in data["resolve"]["nodes"]}
    members = {p["id"]: p["name"] for p in data["packages"] if p["id"] in set(data["workspace_members"])}
    start = [i for i, name in members.items() if not roots or name in roots]
    assert start and (not roots or {members[i] for i in start} == set(roots)), "Raíz desconocida"
    seen, todo = set(start), list(start)
    while todo:
        for dep in nodes[todo.pop()]["deps"]:
            if dep["pkg"] not in seen and any(k["kind"] != "dev" for k in dep["dep_kinds"]):
                seen.add(dep["pkg"])
                todo.append(dep["pkg"])
    return seen, nodes


def wintun(script):
    """Wintun se descarga al instalar: versión y SHA-256 salen del mismo script que lo verifica."""
    text = Path(script).read_text()
    version = re.search(r"wintun-(\d+\.\d+(?:\.\d+)?)\.zip'", text).group(1)
    sha = re.search(r"\$sha256 = '([0-9a-f]{64})'", text).group(1)
    return [component("wintun", version, "wintun:" + version, hashes=[{"alg": "SHA-256", "content": sha}],
                      licenses=[{"license": {"name": "Wintun (excepción de controlador, ver docs/architecture/dependencies.md)"}}])]


def deb_depends(script):
    """Dependencias de ejecución declaradas en el control del .deb (sin versión resuelta)."""
    line = re.search(r"^Depends: (.+)$", Path(script).read_text(), re.M).group(1)
    out = []
    for item in line.split(","):
        m = re.fullmatch(r"\s*([a-z0-9][a-z0-9.+-]*)\s*(?:\((.+)\))?\s*", item)
        assert m, "Depends ilegible: " + item
        out.append(component(m.group(1), m.group(2) or "unversioned", "deb-depends:" + m.group(1)))
    return out


def rust(metadata, lock, roots=(), wintun_script=None, deb_script=None):
    data = json.loads(Path(metadata).read_text())
    checksums = {(p["name"], p["version"]): p.get("checksum") for p in tomllib.loads(Path(lock).read_text())["package"]}
    keep, nodes = production(data, set(roots))
    components = []
    for p in data["packages"]:
        if p["id"] not in keep:
            continue
        c = component(p["name"], p["version"], p["id"])
        checksum = checksums.get((p["name"], p["version"]))
        if checksum:
            c["hashes"] = [{"alg": "SHA-256", "content": checksum}]
        if p.get("license"):
            c["licenses"] = [{"expression": p["license"]}]
        components.append(c)
    deps = [{"ref": i, "dependsOn": sorted(d["pkg"] for d in nodes[i]["deps"] if d["pkg"] in keep and any(k["kind"] != "dev" for k in d["dep_kinds"]))} for i in sorted(keep)]
    if wintun_script:
        components += wintun(wintun_script)
    if deb_script:
        components += deb_depends(deb_script)
    return components, deps


def panel(lock):
    # Parser deliberadamente limitado al lockfile pnpm v9: falla ante otro formato.
    text = Path(lock).read_text()
    assert text.startswith("lockfileVersion: '9.0'")
    sections = {"packages": {}, "snapshots": {}}
    section = None
    key = None
    for line in text.splitlines():
        if not line.strip():
            continue
        if line and not line.startswith(" "):
            section = line.rstrip(":") if line in ("packages:", "snapshots:") else None
        elif section:
            match = re.fullmatch(r"  (\S.*?):(?: \{\})?", line)
            if match:
                key = match[1].strip("'\"")
                sections[section][key] = []
            elif key:
                sections[section][key].append(line)
    components = []
    for key, lines in sections["packages"].items():
        name, version = key.rsplit("@", 1)
        c = component(name, version, "npm:" + key)
        integrity = re.search(r"integrity: (sha(?:256|512))-([A-Za-z0-9+/=]+)", "\n".join(lines))
        if integrity:
            c["hashes"] = [{"alg": "SHA-" + integrity[1][3:], "content": base64.b64decode(integrity[2], validate=True).hex()}]
        components.append(c)
    refs = {c["bom-ref"] for c in components}
    edges = {ref: set() for ref in refs}
    for key, lines in sections["snapshots"].items():
        ref = "npm:" + key.split("(", 1)[0]
        assert ref in refs, key
        active = False
        for line in lines:
            if re.fullmatch(r"    (?:optionalDependencies|dependencies):", line):
                active = True
            elif re.match(r"    \S", line):
                active = False
            elif active:
                m = re.fullmatch(r"      (.+): (.+)", line)
                assert m, line
                target = "npm:" + m[1].strip("'\"") + "@" + m[2].strip("'\"").split("(", 1)[0]
                assert target in refs, target
                edges[ref].add(target)
    assert components
    return components, [{"ref": ref, "dependsOn": sorted(deps)} for ref, deps in sorted(edges.items())]


def image(reference):
    container = subprocess.check_output(["docker", "create", "--network", "none", reference], text=True).strip()
    try:
        with tempfile.TemporaryFile() as output:
            subprocess.run(["docker", "export", container], stdout=output, check=True)
            output.seek(0)
            components = []
            with tarfile.open(fileobj=output) as archive:
                names = {m.name.lstrip("./"): m for m in archive.getmembers()}
                statuses = [member for name, member in names.items() if member.isfile() and
                            (name == "var/lib/dpkg/status" or
                             (name.startswith("var/lib/dpkg/status.d/") and not name.endswith(".md5sums")))]
                if statuses:
                    for member in statuses:
                        status = archive.extractfile(member).read().decode()
                        for entry in status.split("\n\n"):
                            fields = dict(line.split(": ", 1) for line in entry.splitlines() if ": " in line and not line.startswith(" "))
                            if "Package" in fields and fields.get("Status", "install ok installed") == "install ok installed":
                                name, version = fields["Package"], fields["Version"]
                                components.append(component(name, version, "deb:" + name))
                elif "lib/apk/db/installed" in names:
                    status = archive.extractfile(names["lib/apk/db/installed"]).read().decode()
                    for entry in status.split("\n\n"):
                        fields = dict(line.split(":", 1) for line in entry.splitlines() if ":" in line)
                        if "P" in fields:
                            components.append(component(fields["P"], fields["V"], "apk:" + fields["P"]))
                for name, member in names.items():
                    if member.isfile() and name.startswith(("usr/local/bin/", "usr/bin/", "bin/")) and member.mode & 0o111:
                        content = archive.extractfile(member).read()
                        components.append(component(name, "unversioned", "file:" + name, type="file", hashes=[{"alg": "SHA-256", "content": hashlib.sha256(content).hexdigest()}]))
                assert components, "Imagen sin inventario reconocible"
                return components, []
    finally:
        subprocess.run(["docker", "rm", container], check=True, stdout=subprocess.DEVNULL)


def golang(listing, gosum):
    """Módulos Go enlazados en el binario. `listing` es la salida de
    `go list -deps -tags production -f '{{with .Module}}{{if not .Main}}{{.Path}}\t{{.Version}}{{end}}{{end}}' .`
    (una línea `ruta<TAB>versión` por paquete; se repiten por módulo). Sin dependencias de pruebas ni de otras plataformas."""
    sums = {}
    for line in Path(gosum).read_text().splitlines():
        fields = line.split()
        if len(fields) == 3 and not fields[1].endswith("/go.mod"):
            sums[(fields[0], fields[1])] = fields[2]
    modules = set()
    for line in Path(listing).read_text().splitlines():
        if line.strip():
            path, version = line.split("\t")
            modules.add((path, version))
    assert modules, "Sin módulos: ¿se ejecutó `go list` en apps/desktop?"
    components = []
    for path, version in sorted(modules):
        ref = f"golang:{path}@{version}"
        c = component(path, version, ref, purl=f"pkg:golang/{path}@{version}")
        assert (path, version) in sums, f"{path}@{version} no está en go.sum"
        c["properties"] = [{"name": "go:sum", "value": sums[(path, version)]}]
        components.append(c)
    return components, [{"ref": c["bom-ref"], "dependsOn": []} for c in components]


def emit(kind, source, output, version, commit, lock="Cargo.lock", roots=(), target=None, wintun_script=None, deb_script=None, gosum="apps/desktop/go.sum"):
    properties = [{"name": "atenea:commit", "value": commit}]
    if kind == "rust":
        components, dependencies = rust(source, lock, roots, wintun_script, deb_script)
        if target:
            properties.append({"name": "atenea:target", "value": target})
    elif kind == "go":
        components, dependencies = golang(source, gosum)
        if target:
            properties.append({"name": "atenea:target", "value": target})
    elif kind == "panel":
        components, dependencies = panel(source)
    else:
        components, dependencies = image(source)
    bom = {"bomFormat": "CycloneDX", "specVersion": "1.5", "version": 1,
           "metadata": {"component": component("atenea-one-" + kind, version, "atenea:" + kind, type="application"),
                        "properties": properties},
           "components": sorted(components, key=lambda c: c["bom-ref"]), "dependencies": dependencies}
    validate(bom)
    Path(output).write_text(json.dumps(bom, sort_keys=True, indent=2) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kind", choices=["rust", "panel", "image", "go"])
    parser.add_argument("source")
    parser.add_argument("output")
    parser.add_argument("--version", required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--lock", default="Cargo.lock")
    parser.add_argument("--root", action="append", default=[], help="miembro del workspace que se distribuye (repetible)")
    parser.add_argument("--target", help="triple (`rust`) o GOOS/GOARCH (`go`)")
    parser.add_argument("--wintun", help="get-wintun.ps1: añade Wintun como componente")
    parser.add_argument("--deb-depends", help="packaging/deb/build.sh: añade las dependencias del .deb")
    parser.add_argument("--gosum", default="apps/desktop/go.sum", help="go.sum del módulo (modo `go`)")
    args = parser.parse_args()
    emit(args.kind, args.source, args.output, args.version, args.commit, args.lock, args.root, args.target, args.wintun, args.deb_depends, args.gosum)
