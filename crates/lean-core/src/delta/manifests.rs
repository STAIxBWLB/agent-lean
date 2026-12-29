//! Static dependency identities. Never evaluate a manifest to discover them.

use std::collections::BTreeSet;

pub(super) fn go_modules(text: &str) -> Result<BTreeSet<String>, ()> {
    let mut names = BTreeSet::new();
    let mut module = false;
    let mut block = None;
    for line in text.lines() {
        let line = line.split_once("//").map_or(line, |(code, _)| code).trim();
        if line.is_empty() {
            continue;
        }
        if line == ")" {
            block.take().ok_or(())?;
            continue;
        }
        let (directive, value) = if let Some(kind) = block {
            (kind, line)
        } else {
            let (kind, rest) = line.split_at(line.find([' ', '\t', '(']).ok_or(())?);
            let value = rest.trim_start();
            if value == "("
                && matches!(
                    kind,
                    "require" | "replace" | "exclude" | "retract" | "tool" | "godebug" | "ignore"
                )
            {
                block = Some(kind);
                continue;
            }
            (kind, value)
        };
        if value.contains(['(', ')']) {
            return Err(());
        }
        let mut words = value.split_whitespace();
        let first = words.next().ok_or(())?;
        match directive {
            "module" | "require" => {
                let name = first
                    .strip_prefix('"')
                    .and_then(|v| v.strip_suffix('"'))
                    .unwrap_or(first);
                if name.is_empty()
                    || !name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"-._~/".contains(&c))
                {
                    return Err(());
                }
                if directive == "require" {
                    let version = words.next().and_then(|v| v.strip_prefix('v')).ok_or(())?;
                    if !version.starts_with(|c: char| c.is_ascii_digit()) {
                        return Err(());
                    }
                    names.insert(name.to_owned());
                } else if std::mem::replace(&mut module, true) {
                    return Err(());
                }
                if words.next().is_some() {
                    return Err(());
                }
            }
            "go" | "toolchain" | "replace" | "exclude" | "retract" | "tool" | "godebug"
            | "ignore" => {}
            _ => return Err(()),
        }
    }
    (module && block.is_none()).then_some(names).ok_or(())
}

/// Read one Swift token, skipping comments. Reject constructs that could hide
/// a delimiter or change which dependencies are active, including interpolation.
fn token<'a>(src: &mut &'a str) -> Result<&'a str, ()> {
    loop {
        *src = src.trim_start();
        if src.starts_with("//") {
            *src = &src[src.find(['\r', '\n']).unwrap_or(src.len())..];
        } else if let Some(mut rest) = src.strip_prefix("/*") {
            let mut depth = 1;
            while depth > 0 {
                rest = &rest[rest.find(['*', '/']).ok_or(())?..];
                if let Some(after) = rest.strip_prefix("*/") {
                    depth -= 1;
                    rest = after;
                } else if let Some(after) = rest.strip_prefix("/*") {
                    depth += 1;
                    rest = after;
                } else {
                    rest = &rest[1..];
                }
            }
            *src = rest;
        } else {
            break;
        }
    }
    let n = if let Some(rest) = src.strip_prefix('"') {
        let end = rest.find('"').ok_or(())?;
        if rest[..end].contains(['\\', '\r', '\n']) || src.starts_with("\"\"\"") {
            return Err(());
        }
        end + 2
    } else if src.is_empty() {
        return Ok("");
    } else if src.starts_with(['(', ')', '[', ']', '.', ':', ',', '=', '-', '<', '>', '+']) {
        1
    } else {
        let n = src
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
            .count();
        if n == 0 {
            return Err(());
        }
        n
    };
    let (word, rest) = src.split_at(n);
    *src = rest;
    Ok(word)
}

/// Visit only the arguments of this call or elements of this array. Nested
/// targets can have their own unrelated `dependencies` labels.
fn items<'a>(
    mut src: &'a str,
    open: &str,
    mut visit: impl FnMut(&'a str) -> Result<(), ()>,
) -> Result<(), ()> {
    if token(&mut src)? != open {
        return Err(());
    }
    let close = if open == "(" { ")" } else { "]" };
    let mut nested = Vec::new();
    let mut start = src;
    let mut empty = true;
    loop {
        let before = src;
        let t = token(&mut src)?;
        if nested.is_empty() && (t == "," || t == close) {
            if !empty {
                visit(&start[..start.len() - before.len()])?;
            } else if t == "," {
                return Err(());
            }
            if t == close {
                return if token(&mut src)?.is_empty() {
                    Ok(())
                } else {
                    Err(())
                };
            }
            start = src;
            empty = true;
            continue;
        }
        match t {
            "" => return Err(()),
            "(" => nested.push(b')'),
            "[" => nested.push(b']'),
            ")" | "]" if nested.pop() != Some(t.as_bytes()[0]) => return Err(()),
            _ => {}
        }
        empty = false;
    }
}

fn literal(mut src: &str) -> Result<&str, ()> {
    let s = token(&mut src)?
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .ok_or(())?;
    if s.trim().is_empty() || s.contains(char::is_control) || !token(&mut src)?.is_empty() {
        return Err(());
    }
    Ok(s)
}

fn labeled(mut arg: &str) -> Result<(&str, &str), ()> {
    let key = token(&mut arg)?;
    if token(&mut arg)? != ":" || arg.trim().is_empty() {
        return Err(());
    }
    Ok((key, arg))
}

fn swift_identity(mut item: &str) -> Result<&str, ()> {
    if token(&mut item)? != "." || token(&mut item)? != "package" {
        return Err(());
    }
    let mut id = None;
    items(item, "(", |arg| {
        let (key, value) = labeled(arg)?;
        let value = literal(value)?;
        match key {
            // Do not put URL userinfo or query strings in a dependency report.
            "url" if value.contains(['@', '?', '#']) => return Err(()),
            "url" | "path" if id.is_none() => id = Some(value),
            "name" | "from" | "exact" | "branch" | "revision" => {}
            _ => return Err(()),
        }
        Ok(())
    })?;
    id.ok_or(())
}

pub(super) fn swift_packages(mut text: &str) -> Result<BTreeSet<String>, ()> {
    let mut first = token(&mut text)?;
    if first == "import" && token(&mut text)? == "PackageDescription" {
        first = token(&mut text)?;
    }
    if first == "let" && token(&mut text)? == "package" && token(&mut text)? == "=" {
        first = token(&mut text)?;
    }
    if first != "Package" {
        return Err(());
    }
    let mut name = None;
    let mut deps = None;
    items(text, "(", |arg| {
        let (key, value) = labeled(arg)?;
        match key {
            "name" if name.is_none() => name = Some(literal(value)?),
            "dependencies" if deps.is_none() => deps = Some(value),
            "name" | "dependencies" => return Err(()),
            _ => {}
        }
        Ok(())
    })?;
    name.ok_or(())?;
    let mut names = BTreeSet::new();
    if let Some(list) = deps {
        items(list, "[", |item| {
            names.insert(swift_identity(item)?.to_owned());
            Ok(())
        })?;
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn go_compares_only_require_names() {
        let text = "module x\ngo 1.24\nrequire y v1\nrequire (\n\
            // require skipped v2\nexample.org/foo v1.2.0 // indirect\n\
            example.org/bar v1.0.0-rc.1\n)\n\
            replace (\nexample.org/bar => ../local\n)\nexclude y v2\n";
        assert_eq!(
            go_modules(text).unwrap().into_iter().collect::<Vec<_>>(),
            ["example.org/bar", "example.org/foo", "y"]
        );
        assert!(go_modules("module x\n").unwrap().is_empty());
        assert_eq!(
            go_modules("module x\nrequire y v1"),
            go_modules("module x\nrequire y v2")
        );
        for bad in [
            "",
            "module x\nrequire y",
            "module x\nrequire (\ny v1",
            "module x\n)",
            "module x\nrequire y v1 extra",
        ] {
            assert!(go_modules(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn swift_only_reads_the_package_dependency_list() {
        let src = r#"// swift-tools-version: 6.0
            import PackageDescription
            let package = Package(
                name: "App",
                dependencies: [
                    // .package(path: "ignored"),
                    .package(url: "https://example.org/a.git", from: "1.0.0"),
                    /* skipped /* ] */ ) */
                    .package(name: "B", path: "../로컬 (B)"),
                ],
                targets: [.target(name: "App", dependencies: ["B"])])"#;
        assert_eq!(
            swift_packages(src).unwrap().into_iter().collect::<Vec<_>>(),
            ["../로컬 (B)", "https://example.org/a.git"]
        );
        assert!(
            swift_packages(r#"Package(name: "App")"#)
                .unwrap()
                .is_empty()
        );
        assert!(
            swift_packages(r#"Package(name: "App", dependencies: [])"#)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn swift_refuses_partial_or_dynamic_results() {
        for bad in [
            "findPackages()",
            r#"[.package(url: "https://user@example.org/a", from: "1")]"#,
            r#"[.package(path: "a"), .package(url: env)]"#,
            r#"[.package(path: "a" + suffix)]"#,
            r#"[.package(url: "https://example.org/\(name)")]"#,
            r#"[.package(url: "a", path: "b")]"#,
            r#"[.package(id: "a", from: "1.0.0")]"#,
            r#"[.package(path: "a"]"#,
            "[] + extras",
            "[], dependencies: []",
            "[] /*",
            "[])\npackage.dependencies.append(other",
        ] {
            let manifest = format!(r#"let package = Package(name: "App", dependencies: {bad})"#);
            assert!(swift_packages(&manifest).is_err(), "{bad}");
        }
    }
}
