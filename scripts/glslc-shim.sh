#!/bin/sh
# glslc -> glslangValidator argument shim (used only for Ubuntu 22.04 builds
# where the distro does not package shaderc's glslc binary).
stage=comp
target=vulkan1.2
input=""
output=""
defines=""
while [ $# -gt 0 ]; do
    case "$1" in
        -fshader-stage=*) stage=${1#*=} ;;
        --target-env=*) target=${1#*=} ;;
        -D*) defines="$defines $1" ;;
        -MF|-MT|-MJ) shift ;;
        -o) shift; output=$1 ;;
        -*) ;;
        *) input=$1 ;;
    esac
    shift
done
# ggml probes optional shader extensions by compiling feature-test shaders with
# glslc and matching this exact diagnostic. The older glslang in Ubuntu 22.04
# does not implement them, so report them as unavailable; ggml then builds its
# portable shader paths instead.
case "$input" in
    */feature-tests/coopmat.comp) probe_ext=GL_KHR_cooperative_matrix ;;
    */feature-tests/coopmat2.comp) probe_ext=GL_NV_cooperative_matrix2 ;;
    */feature-tests/coopmat2_decode_vector.comp) probe_ext=GL_NV_cooperative_matrix_decode_vector ;;
    */feature-tests/coopmat_maintenance1.comp) probe_ext=GL_EXT_cooperative_matrix_maintenance1 ;;
    */feature-tests/integer_dot.comp) probe_ext=GL_EXT_integer_dot_product ;;
    */feature-tests/bfloat16.comp) probe_ext=GL_EXT_bfloat16 ;;
    */feature-tests/float_e2m1.comp) probe_ext=GL_EXT_float_e2m1 ;;
    */feature-tests/float_e4m3.comp) probe_ext=GL_EXT_float_e4m3 ;;
    *) probe_ext="" ;;
esac
if [ -n "$probe_ext" ] && [ "$output" = "-" ]; then
    echo "error: extension not supported: $probe_ext" >&2
    exit 1
fi
case "$stage" in
    compute) stage=comp ;;
    vertex) stage=vert ;;
    fragment) stage=frag ;;
    geometry) stage=geom ;;
    tessellation_control) stage=tesc ;;
    tessellation_evaluation) stage=tese ;;
esac
dir=$(dirname "$input")
tmp="$(mktemp "${TMPDIR:-/tmp}/vd-glslc-XXXXXX.comp")" || exit 1
trap 'rm -f "$tmp"' EXIT INT TERM
{
    head -n 1 "$input"
    echo "#extension GL_GOOGLE_include_directive : enable"
    tail -n +2 "$input"
} > "$tmp"
# shellcheck disable=SC2086
glslangValidator -V --target-env "$target" -S "$stage" -I"$dir" $defines -o "$output" "$tmp"
exit $?
