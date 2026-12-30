//! Lightweight pure-Rust transpiler from Wallpaper Engine hybrid GLSL (`.vert` / `.frag`)
//! into Direct3D 11 HLSL (`vs_5_0` / `ps_5_0`). Zero external crates, zero Chromium.
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use std::collections::{BTreeSet, HashMap};

fn eval_cond_atom(atom: &str, defines: &HashMap<String, i32>, enable_skinning: bool) -> bool {
    let mut a = atom.trim();
    if a.is_empty() {
        return false;
    }
    let mut negate = false;
    while let Some(rest) = a.strip_prefix('!') {
        negate = !negate;
        a = rest.trim();
    }
    if let Some(inner) = a.strip_prefix("defined").map(|s| s.trim()) {
        let name = inner.trim_start_matches('(').trim_end_matches(')').trim();
        let is_def = (name == "SKINNING" || name == "BONECOUNT") && enable_skinning
            || defines.contains_key(name);
        return if negate { !is_def } else { is_def };
    }
    let val = |tok: &str| -> i32 {
        let t = tok.trim();
        if t == "SKINNING" {
            return if enable_skinning { 1 } else { 0 };
        }
        if t == "BONECOUNT" {
            return if enable_skinning { 64 } else { 0 };
        }
        if let Ok(n) = t.parse::<i32>() {
            return n;
        }
        *defines.get(t).unwrap_or(&0)
    };
    let result = if let Some((op, cmp)) = [
        ("==", 0),
        ("!=", 1),
        (">=", 2),
        ("<=", 3),
        (">", 4),
        ("<", 5),
    ]
    .into_iter()
    .find(|(op, _)| a.contains(op))
    {
        let (lhs, rhs) = a.split_once(op).unwrap_or((a, "0"));
        let l = val(lhs);
        let r = val(rhs);
        match cmp {
            0 => l == r,
            1 => l != r,
            2 => l >= r,
            3 => l <= r,
            4 => l > r,
            _ => l < r,
        }
    } else {
        val(a) != 0
    };
    if negate { !result } else { result }
}

fn eval_if_expr(expr: &str, defines: &HashMap<String, i32>, enable_skinning: bool) -> bool {
    let mut s = expr.trim().to_string();
    // Iteratively resolve innermost parenthesized subexpressions (handling `defined(X)`).
    while let Some(close) = s.find(')') {
        let prefix = &s[..close];
        let Some(open) = prefix.rfind('(') else {
            break;
        };
        let before = s[..open].trim_end();
        if before.ends_with("defined") {
            let name = s[open + 1..close].trim();
            let flag = if (name == "SKINNING" || name == "BONECOUNT") && enable_skinning
                || defines.contains_key(name)
            {
                "1"
            } else {
                "0"
            };
            let d_start = before.len() - "defined".len();
            s.replace_range(d_start..=close, flag);
            continue;
        }
        let inner = &s[open + 1..close];
        let sub = if eval_if_expr(inner, defines, enable_skinning) {
            "1"
        } else {
            "0"
        };
        s.replace_range(open..=close, sub);
    }
    s.split("||").any(|or_part| {
        or_part
            .split("&&")
            .all(|and_part| eval_cond_atom(and_part, defines, enable_skinning))
    })
}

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

fn strip_preprocessor_and_comments(
    src: &str,
    enable_skinning: bool,
    initial_defines: &HashMap<String, i32>,
) -> String {
    let mut out = String::with_capacity(src.len());
    // Stack tuple: (parent_active, branch_active, any_branch_taken)
    let mut stack: Vec<(bool, bool, bool)> = Vec::new();
    let mut defines = initial_defines.clone();
    let active = |st: &[(bool, bool, bool)]| st.iter().all(|&(p, b, _)| p && b);

    for raw_line in src.lines() {
        let line = raw_line.split("//").next().unwrap_or("");
        let trim = line.trim();
        if let Some(rest) = trim.strip_prefix("#define ") {
            if active(&stack) {
                let mut parts = rest.split_whitespace();
                if let Some(name) = parts.next() {
                    let val = parts
                        .next()
                        .and_then(|v| v.parse::<i32>().ok())
                        .unwrap_or(1);
                    defines.insert(name.to_string(), val);
                }
            }
            continue;
        }
        if let Some(rest) = trim.strip_prefix("#ifdef ") {
            let parent = active(&stack);
            let name = rest.split_whitespace().next().unwrap_or("");
            let take = parent
                && ((name == "SKINNING" && enable_skinning) || defines.contains_key(name));
            stack.push((parent, take, take));
            continue;
        }
        if let Some(rest) = trim.strip_prefix("#ifndef ") {
            let parent = active(&stack);
            let name = rest.split_whitespace().next().unwrap_or("");
            let take = parent
                && !((name == "SKINNING" && enable_skinning) || defines.contains_key(name));
            stack.push((parent, take, take));
            continue;
        }
        if let Some(rest) = trim.strip_prefix("#if ") {
            let parent = active(&stack);
            let take = parent && eval_if_expr(rest, &defines, enable_skinning);
            stack.push((parent, take, take));
            continue;
        }
        if let Some(rest) = trim.strip_prefix("#elif ") {
            if let Some((parent, branch, taken)) = stack.last_mut() {
                if *parent && !*taken && eval_if_expr(rest, &defines, enable_skinning) {
                    *branch = true;
                    *taken = true;
                } else {
                    *branch = false;
                }
            }
            continue;
        }
        if trim == "#else" {
            if let Some((parent, branch, taken)) = stack.last_mut() {
                *branch = *parent && !*taken;
                *taken = true;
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

const SHARED_PKG_CB_HLSL: &str = "cbuffer PkgCB : register(b0) {\n\
\trow_major float4x4 g_ModelViewProjectionMatrix;\n\
\tfloat4 g_Color4;\n\
\tfloat4 g_Frame;\n\
\tfloat4 g_Core;\n\
\tfloat4 g_Plucks[19];\n\
\tfloat4 g_TimeVec;\n\
\tfloat4 g_Audio;\n\
\tfloat4 g_TexRes;\n\
\tfloat4 g_MouseVel;\n\
\tfloat4 g_Origin;\n\
};\n";

/// Transpiles a Wallpaper Engine `.frag` pixel shader into HLSL (`ps_5_0`, entry `ps_main`).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn transpile_we_frag_to_hlsl_with_combos(
    raw_glsl: &str,
    combos: &HashMap<String, i32>,
) -> String {
    let cleaned = strip_preprocessor_and_comments(raw_glsl, false, combos);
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
    hdr.push_str(SHARED_PKG_CB_HLSL);
    hdr.push_str(
        "SamplerState u_samp0 : register(s0);\n\
         SamplerState u_samp1 : register(s1);\n\
         SamplerState u_samp2 : register(s2);\n\
         SamplerState u_samp3 : register(s3);\n\
         float4 _pkg_sample(Texture2D tex, float2 uv) { return tex.Sample(u_samp0, uv); }\n\
         #define g_Time (g_TimeVec.x)\n\
         #define g_PointerPosition (g_TimeVec.zw)\n\
         #define g_Texture0Resolution (float4(g_TexRes.xy, 1.0 / max(g_TexRes.xy, 1.0)))\n",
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
    // Bind each texture slot directly to its matching per-slot `.tex` sampler (`s0..s3`).
    for idx in 0..4u32 {
        body = body.replace(
            &format!("texSample2D(g_Texture{idx},"),
            &format!("g_Texture{idx}.Sample(u_samp{idx},"),
        );
    }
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
    body = body.replace("void main()", "float4 ps_main(VSOut inp) : SV_Target");
    if let Some(ps_idx) = body.find("float4 ps_main(VSOut inp) : SV_Target") {
        if let Some(brace_rel) = body[ps_idx..].find('{') {
            let open_pos = ps_idx + brace_rel + 1;
            body.insert_str(open_pos, "\nfloat4 _bloom_out = float4(0.0, 0.0, 0.0, 1.0);\n");
            if let Some(close_pos) = body.rfind('}') {
                body.insert_str(close_pos, "\nreturn _bloom_out;\n");
            }
        }
    }

    format!("{hdr}\n{body}\n")
}

#[cfg(test)]
pub fn transpile_we_frag_to_hlsl(raw_glsl: &str) -> String {
    transpile_we_frag_to_hlsl_with_combos(raw_glsl, &HashMap::new())
}

/// Returns true when a WE `.vert` shader performs genuine vertex bone skinning (and is not
/// using `g_Bones` purely as a SceneScript float-channel transport buffer).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn shader_supports_vertex_skinning(raw_glsl: &str) -> bool {
    raw_glsl.contains("g_Bones")
        && raw_glsl.contains("a_BlendWeights")
        && !raw_glsl.contains("v_Frame")
        && !raw_glsl.contains("v_Core")
        && !raw_glsl.contains("v_Pluck")
}

/// Transpiles a Wallpaper Engine `.vert` vertex shader into HLSL (`vs_5_0`, entry `vs_main`).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn transpile_we_vert_to_hlsl_ex(
    raw_glsl: &str,
    combos: &HashMap<String, i32>,
    enable_skinning: bool,
) -> String {
    let cleaned = strip_preprocessor_and_comments(raw_glsl, enable_skinning, combos);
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
    hdr.push_str(SHARED_PKG_CB_HLSL);
    if enable_skinning {
        hdr.push_str(
            "cbuffer BonesCB : register(b1) {\n\
             \trow_major float4x3 g_Bones[64];\n\
             };\n",
        );
    }
    hdr.push_str(
        "#define g_Time (g_TimeVec.x)\n\
         #define g_PointerPosition (g_TimeVec.zw)\n\
         #define g_Texture0Resolution (float4(g_TexRes.xy, 1.0 / max(g_TexRes.xy, 1.0)))\n",
    );

    hdr.push_str("struct VSIn {\n");
    let mut attr_names = Vec::new();
    for (ty, name) in &attrs {
        hdr.push_str(&format!("\t{ty} {name} : {};\n", semantic_for_attr(name)));
        attr_names.push(name.clone());
    }
    let has_pos_attr = attr_names.iter().any(|a| a == "a_Position");
    let has_sway_target = !enable_skinning
        && has_pos_attr
        && !varyings
            .iter()
            .any(|(_, n)| matches!(n.as_str(), "v_Pluck" | "v_Dust" | "v_Frame" | "v_Core"));
    if has_sway_target {
        hdr.push_str("\tfloat a_Sway : TEXCOORD1;\n");
    }
    hdr.push_str("};\nstruct VSOut {\n\tfloat4 pos : SV_Position;\n");
    let mut var_names = Vec::new();
    for (i, (ty, name)) in varyings.iter().enumerate() {
        hdr.push_str(&format!("\t{ty} {name} : TEXCOORD{i};\n"));
        var_names.push(name.clone());
    }
    hdr.push_str("};\n");

    let mut body = body_lines.join("\n");
    // Root-pinned GPU breeze + local cursor-brush sway for puppet hair, dress, ribbon, and cape meshes.
    // Root vertices (a_Sway == 0) remain strictly fixed so seams never detach.
    if has_sway_target {
        body = body.replace(
            "vec3 p = a_Position;",
            "vec3 p = a_Position;\n\
             if (g_Origin.z > 0.001 && inp.a_Sway > 0.001) {\n\
             \tfloat _sw = inp.a_Sway * g_Origin.z;\n\
             \tfloat _wt = g_TimeVec.x;\n\
             \tfloat _ph = (g_Origin.x + p.x) * 0.0031 + (g_Origin.y + p.y) * 0.0023;\n\
             \tfloat _brx = (sin(_wt * 1.15 + _ph) * 0.65 + sin(_wt * 2.15 + _ph * 1.6) * 0.35) * 11.5;\n\
             \tfloat _bry = (cos(_wt * 0.88 + _ph * 1.3) * 0.6 + sin(_wt * 1.7 + _ph) * 0.4) * 5.2;\n\
             \tfloat2 _wpx = float2(g_Origin.x + p.x, g_TexRes.w - (g_Origin.y + p.y));\n\
             \tfloat2 _dm = _wpx - g_MouseVel.xy;\n\
             \tfloat _md = length(_dm);\n\
             \tfloat _fall = exp(-(_md * _md) / 88000.0);\n\
             \tfloat2 _dir = _dm / max(_md, 1.0);\n\
             \tfloat2 _mv = float2(g_MouseVel.z, -g_MouseVel.w);\n\
             \tfloat2 _part = float2(_dir.x, -_dir.y) * 18.0 * _fall * saturate(length(_mv) * 1.6 + 0.35);\n\
             \tp.xy += (_sw * (float2(_brx, _bry) + _mv * (58.0 * _fall) + _part));\n\
             }",
        );
    }

    // Exact 19-string catch/bow + damped wave packet displacement for orbital ribbons (`stm_orbit.vert`).
    let has_inline_pluck = var_names.iter().any(|v| v == "v_Pluck")
        && attr_names.iter().any(|a| a == "a_TexCoord")
        && body.contains("v_Pluck=vec2(0.0,0.0);");
    if has_inline_pluck {
        body = body.replace(
            "v_Pluck=vec2(0.0,0.0);",
            "v_Pluck=vec2(0.0,0.0);\n\
             int _pl_idx = clamp((int)(id + 0.5), 0, 18);\n\
             float3 _pl = g_Plucks[_pl_idx].xyz;\n\
             float _pl_hit = _pl.x;\n\
             float _pl_stamp = _pl.y;\n\
             float _pl_qv = _pl.z;\n\
             if (abs(_pl_qv) > 0.00001 || abs(_pl_stamp) > 0.001) {\n\
             \tfloat _pl_delta = inp.a_TexCoord.x - _pl_hit;\n\
             \t_pl_delta -= floor(_pl_delta + 0.5);\n\
             \tfloat _pl_span = abs(_pl_delta) * 6.28318530718 * radius;\n\
             \tfloat _pl_reach = clamp(length(direction) * lens, 0.39, 1.32);\n\
             \tfloat _pl_arc = _pl_span * _pl_reach;\n\
             \tfloat _pl_bell = 1.0 - smoothstep(0.0, 410.0 + 3.0 * id, _pl_arc);\n\
             \tfloat _pl_tension = min(1.0, abs(_pl_qv) / 20.0) * _pl_bell;\n\
             \tshift += _pl_qv * _pl_bell;\n\
             \tv_Pluck.y = 0.27 * _pl_tension;\n\
             \tif (abs(_pl_stamp) > 1.0) {\n\
             \t\tfloat _pl_str = floor(0.5 * abs(_pl_stamp));\n\
             \t\tfloat _pl_age = abs(_pl_stamp) - 2.0 * _pl_str - 0.25;\n\
             \t\tfloat _pl_x = (_pl_arc - 1250.0 * _pl_age) / 88.0;\n\
             \t\tfloat _pl_env = smoothstep(0.0, 0.075, _pl_age) * exp(-1.72 * _pl_age) * (1.0 - smoothstep(0.84, 1.2, _pl_age));\n\
             \t\tfloat _pl_pkt = _pl_env * smoothstep(0.0, 74.0, _pl_arc) * _pl_str / 64.0;\n\
             \t\tshift += sign(_pl_stamp) * 4.30 * _pl_pkt * exp(-_pl_x * _pl_x) * cos(2.7 * _pl_x);\n\
             \t\tv_Pluck = float2(0.38 * _pl_pkt * exp(-5.0 * _pl_x * _pl_x), 0.097 * _pl_tension);\n\
             \t}\n\
             }",
        );
    }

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
                let mut bridge = String::new();
                if var_names.iter().any(|v| v == "v_Frame") {
                    bridge.push_str("\n_out.v_Frame = g_Frame;\n");
                }
                if var_names.iter().any(|v| v == "v_Core") {
                    bridge.push_str("\n_out.v_Core = g_Core;\n");
                }
                if !has_inline_pluck
                    && var_names.iter().any(|v| v == "v_Pluck")
                    && attr_names.iter().any(|a| a == "a_TexCoord")
                {
                    bridge.push_str(
                        "\nint _pl_idx = clamp((int)(floor(32.0 * inp.a_TexCoord.y) + 0.5), 0, 18);\n\
                         float3 _pl = g_Plucks[_pl_idx].xyz;\n\
                         float2 _pl_sum = float2(0.0, 0.0);\n\
                         if (abs(_pl.z) > 0.00001 || abs(_pl.y) > 0.001) {\n\
                         \tfloat _pl_d = inp.a_TexCoord.x - _pl.x; _pl_d -= floor(_pl_d + 0.5);\n\
                         \tfloat _pl_arc = abs(_pl_d) * 6.28318530718 * 1450.0;\n\
                         \tfloat _pl_bell = 1.0 - smoothstep(0.0, 410.0, _pl_arc);\n\
                         \t_pl_sum.y = 0.27 * min(1.0, abs(_pl.z) / 20.0) * _pl_bell;\n\
                         \tif (abs(_pl.y) > 1.0) {\n\
                         \t\tfloat _pl_str = floor(0.5 * abs(_pl.y));\n\
                         \t\tfloat _pl_age = abs(_pl.y) - 2.0 * _pl_str - 0.25;\n\
                         \t\tfloat _pl_x = (_pl_arc - 1250.0 * _pl_age) / 88.0;\n\
                         \t\tfloat _pl_env = smoothstep(0.0, 0.075, _pl_age) * exp(-1.72 * _pl_age);\n\
                         \t\t_pl_sum.x = 0.38 * _pl_env * (_pl_str / 64.0) * exp(-5.0 * _pl_x * _pl_x);\n\
                         \t}\n\
                         }\n\
                         _out.v_Pluck = saturate(_pl_sum);\n",
                    );
                }
                bridge.push_str("\nreturn _out;\n");
                body.insert_str(close_pos, &bridge);
            }
        }
    }

    format!("{hdr}\n{body}\n")
}

#[cfg(test)]
pub fn transpile_we_vert_to_hlsl(raw_glsl: &str) -> String {
    transpile_we_vert_to_hlsl_ex(raw_glsl, &HashMap::new(), false)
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

    #[test]
    fn preprocessor_evaluates_define_and_if_expressions() {
        let empty = HashMap::new();
        let src_outer = "#define INNER 0\n#if INNER == 0\nOUTER_OK\n#else\nBAD\n#endif\n#if INNER == 1\nBAD2\n#endif\n";
        let out_outer = strip_preprocessor_and_comments(src_outer, false, &empty);
        assert!(out_outer.contains("OUTER_OK"));
        assert!(!out_outer.contains("BAD"));

        let src_inner = "#define INNER 1\n#if INNER == 0\nBAD\n#else\nINNER_OK\n#endif\n#if INNER == 1\nINNER_ONLY\n#endif\n";
        let out_inner = strip_preprocessor_and_comments(src_inner, false, &empty);
        assert!(out_inner.contains("INNER_OK"));
        assert!(out_inner.contains("INNER_ONLY"));
        assert!(!out_inner.contains("BAD"));

        let mut combos = HashMap::new();
        combos.insert("BLOOM_MODE".to_string(), 2);
        let ext = "#ifdef BLOOM_MODE\nDEF_OK\n#endif\n#ifndef MISSING_X\nNDEF_OK\n#endif\n#if defined(BLOOM_MODE) && !(BLOOM_MODE == 1)\nEXPR_OK\n#elif BLOOM_MODE == 1\nBAD_ELIF\n#else\nBAD_ELSE\n#endif\n";
        let ext_out = strip_preprocessor_and_comments(ext, false, &combos);
        assert!(ext_out.contains("DEF_OK"));
        assert!(ext_out.contains("NDEF_OK"));
        assert!(ext_out.contains("EXPR_OK"));
        assert!(!ext_out.contains("BAD_"));

        let vert_out = transpile_we_vert_to_hlsl(
            "uniform mat4 g_ModelViewProjectionMatrix;\nattribute vec3 a_Position;\nattribute vec2 a_TexCoord;\nvarying vec4 v_Frame;\nvarying vec4 v_Core;\nvarying vec2 v_Pluck;\nvoid main(){v_Frame=vec4(0.0);v_Core=vec4(0.0);v_Pluck=vec2(0.0);gl_Position=vec4(a_Position,1.0);}",
        );
        assert!(vert_out.contains("_out.v_Frame = g_Frame;"));
        assert!(vert_out.contains("_out.v_Core = g_Core;"));
        assert!(vert_out.contains("g_Plucks[_pl_idx]"));
    }
}
