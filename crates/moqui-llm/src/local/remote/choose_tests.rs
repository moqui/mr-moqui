/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

//! Which helper `ml@helper` names: a name found beside the server's executable first, a path as it is, and the GPU
//! helpers `auto` tries for each tensor engine.

use super::*;

#[test]
fn a_named_helper_is_looked_for_beside_the_servers_executable_first() {
    let dir = std::env::temp_dir().join(format!("moqui-ml-choose-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("moqui");
    let beside = dir.join(format!("{CUDA_HELPER}{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&beside, "").unwrap();
    assert_eq!(named(CUDA_HELPER, Some(&exe)), beside.to_string_lossy());
    // not beside it: the name, which the spawn looks up on the PATH
    assert_eq!(named(VULKAN_HELPER, Some(&exe)), VULKAN_HELPER);
    // a path as it is
    let path = dir.join("elsewhere").join(CPU_HELPER).display().to_string();
    assert_eq!(named(&path, Some(&exe)), path);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto_tries_the_vulkan_helper_only_for_burn() {
    let names = |engine| candidates(engine).iter().map(|(name, _)| *name).collect::<Vec<_>>();
    assert_eq!(names(TensorEngine::Candle), [CUDA_HELPER]);
    assert_eq!(names(TensorEngine::Burn), [CUDA_HELPER, VULKAN_HELPER]);
}
