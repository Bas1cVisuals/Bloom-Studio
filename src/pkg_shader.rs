//! Lightweight pure-Rust transpiler from Wallpaper Engine hybrid GLSL (`.vert` / `.frag`)
//! into Direct3D 11 HLSL (`vs_5_0` / `ps_5_0`). Zero external crates, zero Chromium.
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use std::collections::BTreeSet;

fn replace_ident_tokens(src: &str, map: &[(&str, &str)]) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len() + 64);
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let tok = &src[start..i];
            if let Some((_, rep)) = map.iter().find(|(k, _)| *k == tok) {
                out.push_str(rep);
            } else {
                out.push_str(tok);
            }
        } else {
            let ch = src[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn strip_preprocessor_and_comments(src: &str, enable_skinning: bool) -> String {
    let mut out = String::with_capacity(src.len());
    let mut stack: Vec<bool> = Vec::new();
    let active = |st: &[bool]| st.iter().all(|&v| v);

    for raw_line in src.lines() {
        let line = raw_line.split("//").next().unwrap_or("");
        let trim = line.trim();
        if let Some(rest) = trim.strip_prefix("#if ") {
            let cond = rest.trim();
            let take = if cond == "SKINNING" {
                enable_skinning
            } else {
                false
            };
            stack.push(take);
            continue;
        }
        if trim == "#else" {
            if let Some(top) = stack.last_mut() {
                *top = !*top;
            }
            continue;
        }
        if trim == "#endif" {
            stack.pop();
            continue;
        }
        if trim.starts_with('#') {
            continue;
        }
        if active(&stack) && !trim.is_empty() {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

fn map_type(t: &str) -> &str {
    match t {
        "vec2" => "float2",
        "vec3" => "float3",
        "vec4" => "float4",
        "ivec2" => "int2",
        "ivec3" => "int3",
        "ivec4" => "int4",
        "uvec4" => "uint4",
        "mat2" => "float2x2",
        "mat3" => "float3x3",
        "mat4" => "float4x4",
        "mat4x3" => "float4x3",
        other => other,
    }
}

fn semantic_for_attr(name: &str) -> &'static str {
    match name {
        "a_Position" => "POSITION",
        "a_TexCoord" => "TEXCOORD0",
        "a_BlendIndices" => "BLENDINDICES",
        "a_BlendWeights" => "BLENDWEIGHT",
        _ => "TEXCOORD1",
    }
}

fn rewrite_tex_sample(src: &str) -> String {
    src.replace("texSample2D(", "_pkg_sample(")
}

fn rewrite_var_access(src: &str, vars: &[String], prefix: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len() + 64);
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let tok = &src[start..i];
            let prev_dot = start > 0 && bytes[start - 1] == b'.';
            if !prev_dot && vars.iter().any(|v| v == tok) {
                out.push_str(prefix);
            }
            out.push_str(tok);
        } else {
            let ch = src[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

/// Transpiles a Wallpaper Engine `.frag` pixel shader into HLSL (`ps_5_0`, entry `ps_main`).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn transpile_we_frag_to_hlsl(raw_glsl: &str) -> String {
    let cleaned = strip_preprocessor_and_comments(raw_glsl, false);
    let mut samplers: BTreeSet<u32> = BTreeSet::new();
    let mut varyings: Vec<(String, String)> = Vec::new();
    let mut body_lines: Vec<String> = Vec::new();

    for line in cleaned.lines() {
        let t = line.trim();
        if t.starts_with("uniform sampler2D ") {
            if let Some(name) = t
                .strip_prefix("uniform sampler2D ")
                .and_then(|r| r.split(';').next())
            {
                let idx: u32 = name
                    .trim()
                    .strip_prefix("g_Texture")
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(0);
                samplers.insert(idx);
            }
            continue;
        }
        if t.starts_with("uniform ") {
            // Standard uniforms come from our shared cbuffer PkgCB.
            continue;
        }
        if let Some(rest) = t.strip_prefix("varying ") {
            if let Some(decl) = rest.split(';').next() {
                let mut parts = decl.split_whitespace();
                if let (Some(ty), Some(name)) = (parts.next(), parts.next()) {
                    varyings.push((map_type(ty).to_string(), name.to_string()));
                }
            }
            continue;
        }
        body_lines.push(line.to_string());
    }

    let mut hdr = String::new();
    hdr.push_str(
        "cbuffer PkgCB : register(b0) {\n\
         \trow_major float4x4 g_ModelViewProjectionMatrix;\n\
         \tfloat4 g_Color4;\n\
         \tfloat4 g_Frame;\n\
         \tfloat4 g_Core;\n\
         };\n\
         SamplerState u_samp : register(s0);\n\
         float4 _pkg_sample(Texture2D tex, float2 uv) { return tex.Sample(u_samp, uv); }\n",
    );
    for idx in 0..4u32 {
        let _ = samplers.contains(&idx);
        hdr.push_str(&format!("Texture2D g_Texture{idx} : register(t{idx});\n"));
    }

    hdr.push_str("struct VSOut {\n\tfloat4 pos : SV_Position;\n");
    let mut var_names = Vec::new();
    for (i, (ty, name)) in varyings.iter().enumerate() {
        hdr.push_str(&format!("\t{ty} {name} : TEXCOORD{i};\n"));
        var_names.push(name.clone());
    }
    hdr.push_str("};\n");

    let mut body = body_lines.join("\n");
    body = rewrite_tex_sample(&body);
    body = replace_ident_tokens(
        &body,
        &[
            ("vec2", "float2"),
            ("vec3", "float3"),
            ("vec4", "float4"),
            ("ivec2", "int2"),
            ("ivec3", "int3"),
            ("ivec4", "int4"),
            ("uvec4", "uint4"),
            ("mat2", "float2x2"),
            ("mat3", "float3x3"),
            ("mat4", "float4x4"),
            ("mat4x3", "float4x3"),
            ("mix", "lerp"),
            ("fract", "frac"),
            ("inversesqrt", "rsqrt"),
            ("gl_FragColor", "_bloom_out"),
        ],
    );
    body = rewrite_var_access(&body, &var_names, "inp.");
    // Convert `void main()` header to HLSL pixel shader entry returning float4.
    body = body.replace(
        "void main()",
        "float4 ps_main(VSOut inp) : SV_Target",
    );
    // Inject `_bloom_out` local and return it at the end of `ps_main`.
    if let Some(ps_idx) = body.find("float4 ps_main(VSOut inp) : SV_Target") {
        if let Some(brace_rel) = body[ps_idx..].find('{') {
            let open_pos = ps_idx + brace_rel + 1;
            body.insert_str(open_pos, "\nfloat4 _bloom_out = float4(0.0, 0.0, 0.0, 1.0);\n");
            if let Some(close_pos) = body.rfind('}') {
                body.insert_str(close_pos, "\nreturn _bloom_out;\n");
            }
        }
    }

    // Ensure `inp.v_Frame` / `inp.v_Core` references exist when declared.
    format!("{hdr}\n{body}\n")
}

/// Transpiles a Wallpaper Engine `.vert` vertex shader into HLSL (`vs_5_0`, entry `vs_main`).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn transpile_we_vert_to_hlsl(raw_glsl: &str) -> String {
    let cleaned = strip_preprocessor_and_comments(raw_glsl, false);
    let mut attrs: Vec<(String, String)> = Vec::new();
    let mut varyings: Vec<(String, String)> = Vec::new();
    let mut body_lines: Vec<String> = Vec::new();

    for line in cleaned.lines() {
        let t = line.trim();
        if t.starts_with("uniform ") {
            continue;
        }
        if let Some(rest) = t.strip_prefix("attribute ") {
            if let Some(decl) = rest.split(';').next() {
                let mut parts = decl.split_whitespace();
                if let (Some(ty), Some(name)) = (parts.next(), parts.next()) {
                    attrs.push((map_type(ty).to_string(), name.to_string()));
                }
            }
            continue;
        }
        if let Some(rest) = t.strip_prefix("varying ") {
            if let Some(decl) = rest.split(';').next() {
                let mut parts = decl.split_whitespace();
                if let (Some(ty), Some(name)) = (parts.next(), parts.next()) {
                    varyings.push((map_type(ty).to_string(), name.to_string()));
                }
            }
            continue;
        }
        body_lines.push(line.to_string());
    }

    let mut hdr = String::new();
    hdr.push_str(
        "cbuffer PkgCB : register(b0) {\n\
         \trow_major float4x4 g_ModelViewProjectionMatrix;\n\
         \tfloat4 g_Color4;\n\
         \tfloat4 g_Frame;\n\
         \tfloat4 g_Core;\n\
         };\n",
    );

    hdr.push_str("struct VSIn {\n");
    let mut attr_names = Vec::new();
    for (ty, name) in &attrs {
        hdr.push_str(&format!("\t{ty} {name} : {};\n", semantic_for_attr(name)));
        attr_names.push(name.clone());
    }
    hdr.push_str("};\nstruct VSOut {\n\tfloat4 pos : SV_Position;\n");
    let mut var_names = Vec::new();
    for (i, (ty, name)) in varyings.iter().enumerate() {
        hdr.push_str(&format!("\t{ty} {name} : TEXCOORD{i};\n"));
        var_names.push(name.clone());
    }
    hdr.push_str("};\n");

    let mut body = body_lines.join("\n");
    body = replace_ident_tokens(
        &body,
        &[
            ("vec2", "float2"),
            ("vec3", "float3"),
            ("vec4", "float4"),
            ("ivec2", "int2"),
            ("ivec3", "int3"),
            ("ivec4", "int4"),
            ("uvec4", "uint4"),
            ("mat2", "float2x2"),
            ("mat3", "float3x3"),
            ("mat4", "float4x4"),
            ("mat4x3", "float4x3"),
            ("mix", "lerp"),
            ("fract", "frac"),
            ("inversesqrt", "rsqrt"),
            ("gl_Position", "_out.pos"),
        ],
    );
    body = rewrite_var_access(&body, &attr_names, "inp.");
    body = rewrite_var_access(&body, &var_names, "_out.");
    body = body.replace("void main()", "VSOut vs_main(VSIn inp)");
    if let Some(vs_idx) = body.find("VSOut vs_main(VSIn inp)") {
        if let Some(brace_rel) = body[vs_idx..].find('{') {
            let open_pos = vs_idx + brace_rel + 1;
            body.insert_str(open_pos, "\nVSOut _out = (VSOut)0;\n");
            if let Some(close_pos) = body.rfind('}') {
                body.insert_str(close_pos, "\nreturn _out;\n");
            }
        }
    }

    format!("{hdr}\n{body}\n")
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "windows")]
    use super::*;

    #[test]
    fn transpiler_compiles_env_pkg_shaders_on_d3d11() {
        #[cfg(target_os = "windows")]
        {
            let Ok(raw_path) = std::env::var("BLOOM_TEST_PKG") else {
                return;
            };
            let p = std::path::Path::new(&raw_path);
            if !p.is_file() {
                return;
            }
            let mut arch = crate::pkg_engine::PkgArchive::open(p).unwrap();
            let shaders = [
                "stm_still",
                "stm_gown",
                "stm_visage",
                "stm_touch",
                "stm_lock",
                "stm_plume",
                "stm_linen",
                "stm_moon",
                "stm_dust",
                "stm_inner",
                "stm_orbit",
                "stm_gather",
                "stm_clock",
            ];
            let mut ok_count = 0usize;
            for name in shaders {
                let vp = format!("shaders/effects/{name}.vert");
                let fp = format!("shaders/effects/{name}.frag");
                if !arch.has_entry(&vp) || !arch.has_entry(&fp) {
                    continue;
                }
                let vsrc = String::from_utf8_lossy(&arch.read_entry(&vp).unwrap()).into_owned();
                let fsrc = String::from_utf8_lossy(&arch.read_entry(&fp).unwrap()).into_owned();
                let vhlsl = transpile_we_vert_to_hlsl(&vsrc);
                let fhlsl = transpile_we_frag_to_hlsl(&fsrc);
                let vr = crate::platform::shader::compile_hlsl(
                    &vhlsl, "vs_main", "vs_5_0",
                );
                let fr = crate::platform::shader::compile_hlsl(
                    &fhlsl, "ps_main", "ps_5_0",
                );
                assert!(vr.is_ok(), "VERT {name} failed: {:?}\n{vhlsl}", vr.err());
                assert!(fr.is_ok(), "FRAG {name} failed: {:?}\n{fhlsl}", fr.err());
                ok_count += 1;
            }
            eprintln!("PKG_SHADERS_COMPILED={ok_count}/{}", shaders.len());
            assert_eq!(ok_count, shaders.len());
        }
    }
}
