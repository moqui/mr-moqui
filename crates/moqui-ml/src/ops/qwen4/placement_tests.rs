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

use super::*;

/// Four layers of experts, 1 GB each, behind 2 GB of dense weights.
fn sizes() -> ModelSizes {
    ModelSizes {
        dense: 2 * GIB,
        experts: vec![GIB; 4],
        kv_per_token: 0,
        state: 0,
        cpu_prompts: vec![false; 4],
    }
}

fn config(device_memory: u64) -> PlacementConfig {
    PlacementConfig {
        device_memory: Some(device_memory),
        prefill_chunk: 0,
        ..PlacementConfig::default()
    }
}

#[test]
fn experts_fill_the_budget_from_the_last_layer_with_room_to_copy_one_up() {
    // 2 dense + 1 copy room leaves 2.5 GB: the last two layers' experts.
    let plan = Plan::new(&config(GIB * 11 / 2), &sizes(), None).unwrap();
    assert_eq!(plan.cpu_expert_layers, 2);
    assert_eq!(plan.device_experts, 2 * GIB);
    assert_eq!(plan.prompt_copy, GIB);
    // Everything fits: no layer on the CPU and nothing to copy.
    let plan = Plan::new(&config(6 * GIB + RUNTIME), &sizes(), None).unwrap();
    assert_eq!((plan.cpu_expert_layers, plan.prompt_copy), (0, 0));
}

#[test]
fn the_free_memory_less_the_reserve_is_the_budget_and_an_override_wins() {
    let free = PlacementConfig {
        prefill_chunk: 0,
        reserve: GIB,
        ..PlacementConfig::default()
    };
    let plan = Plan::new(&free, &sizes(), Some(5 * GIB)).unwrap();
    assert_eq!(plan.budget, 4 * GIB);
    let fixed = PlacementConfig {
        cpu_expert_layers: Some(3),
        ..config(6 * GIB + RUNTIME)
    };
    assert_eq!(Plan::new(&fixed, &sizes(), None).unwrap().cpu_expert_layers, 3);
}

#[test]
fn too_small_a_device_says_how_much_it_needs() {
    let err = Plan::new(&config(GIB), &sizes(), None).unwrap_err().to_string();
    // 2 GB of dense weights and the run's own quarter.
    assert!(err.contains("need 2.2 GB"), "{err}");
}

#[test]
fn layers_that_run_prompts_on_the_cpu_need_no_room_to_be_copied_up() {
    // The budget of the first test: without the copy room, a third layer's experts fit on the device.
    let all = ModelSizes {
        cpu_prompts: vec![true; 4],
        ..sizes()
    };
    let plan = Plan::new(&config(GIB * 11 / 2), &all, None).unwrap();
    assert_eq!((plan.cpu_expert_layers, plan.prompt_copy), (1, 0));
    // One layer that would be copied up: room for it again.
    let one = ModelSizes {
        cpu_prompts: vec![true, false, true, true],
        ..sizes()
    };
    let plan = Plan::new(&config(GIB * 11 / 2), &one, None).unwrap();
    assert_eq!((plan.cpu_expert_layers, plan.prompt_copy), (2, GIB));
}
