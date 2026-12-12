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

/// Four layers of experts, 1 GB each, behind 2 GB of dense weights: a quarter of a GB in each layer, 1 GB outside them.
fn sizes() -> ModelSizes {
    ModelSizes {
        dense: 2 * GIB,
        experts: vec![GIB; 4],
        kv_per_token: 0,
        state: 0,
        layer_dense: vec![GIB / 4; 4],
        layer_kv_per_token: vec![0; 4],
        layer_state: vec![0; 4],
        layer_index_per_token: vec![0; 4],
        mtp: 0,
        mtp_kv_per_token: 0,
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

#[test]
fn a_second_gpu_takes_the_first_layers_whole_and_the_device_as_many_as_it_can() {
    // 1 GB outside the layers and 1.25 GB a layer: the device holds the last two, the second GPU the first two.
    let two = PlacementConfig {
        second_device: Some("cuda:1".to_string()),
        ..config(GIB * 7 / 2 + RUNTIME)
    };
    let plan = Plan::split(&two, &sizes(), None, Some(4 * GIB)).unwrap();
    assert_eq!(
        (plan.second_layers, plan.cpu_expert_layers, plan.host_experts),
        (2, 0, 0)
    );
    assert_eq!(plan.device_experts, 2 * GIB);
    assert_eq!(plan.second_used, GIB * 5 / 2 + RUNTIME);
    assert!(
        plan.describe().contains("the first 2 layers whole"),
        "{}",
        plan.describe()
    );
    // All on the device: nothing on the second.
    let plan = Plan::split(&config(6 * GIB + RUNTIME), &sizes(), None, Some(GIB)).unwrap();
    assert_eq!((plan.second_layers, plan.second_used), (0, 0));
}

#[test]
fn a_layers_cache_and_state_go_where_the_layer_does() {
    // The first layer's state, and the last's cache for the context (1 GB): the budget that holds the last two layers
    // without the cache holds only the last with it, and the second GPU takes the state with the first three.
    let sizes = ModelSizes {
        layer_state: vec![GIB / 2, 0, 0, 0],
        layer_kv_per_token: vec![0, 0, 0, 1 << 10],
        ..sizes()
    };
    let long = PlacementConfig {
        context: 1 << 20,
        ..config(GIB * 7 / 2 + RUNTIME)
    };
    let plan = Plan::split(&long, &sizes, None, Some(8 * GIB)).unwrap();
    assert_eq!(plan.second_layers, 3);
    assert_eq!(plan.second_used, GIB * 17 / 4 + RUNTIME);
}

#[test]
fn each_context_on_the_device_has_its_caches() {
    // The last layer's cache for the context is 1 GB at f32: two contexts on the device take 2, so one layer fewer
    // fits.
    let sizes = ModelSizes {
        kv_per_token: 1 << 10,
        layer_kv_per_token: vec![0, 0, 0, 1 << 10],
        ..sizes()
    };
    let one = PlacementConfig {
        context: 1 << 20,
        kv_cache: KvCache::F32,
        ..config(GIB * 9 / 2 + RUNTIME)
    };
    let two = PlacementConfig {
        contexts: 2,
        ..one.clone()
    };
    let (a, b) = (
        Plan::split(&one, &sizes, None, Some(8 * GIB)).unwrap(),
        Plan::split(&two, &sizes, None, Some(8 * GIB)).unwrap(),
    );
    assert_eq!(b.second_layers, a.second_layers + 1);
    let fixed = |c: &PlacementConfig| Plan::new(c, &sizes, None).unwrap().fixed;
    assert_eq!(fixed(&two) - fixed(&one), GIB);
    // and its recurrent state, with those a batched step's check records
    let with_state = ModelSizes {
        state: 100,
        layer_state: vec![100, 0, 0, 0],
        ..sizes.clone()
    };
    let fixed = |c: &PlacementConfig| Plan::new(c, &with_state, None).unwrap().fixed;
    assert_eq!(fixed(&two) - fixed(&one), GIB + 100 * STEP_STATES);
}

#[test]
fn two_gpus_too_small_together_say_what_each_needs() {
    let two = PlacementConfig {
        second_device: Some("cuda:1".to_string()),
        reserve: 0,
        ..config(GIB * 7 / 2 + RUNTIME)
    };
    // The first two layers and the run's own quarter: 2.8 GB of the second GPU's 2.
    let err = Plan::split(&two, &sizes(), None, Some(2 * GIB))
        .unwrap_err()
        .to_string();
    assert!(err.contains("2.8 GB of cuda:1") && err.contains("and 2.0 GB"), "{err}");
}

#[test]
fn the_mtp_block_and_its_cache_are_on_the_device_when_loaded() {
    // Half a GB of block and a quarter of cache: the budget that held two layers' experts holds one.
    let sizes = ModelSizes {
        mtp: GIB / 2,
        mtp_kv_per_token: 1 << 10,
        ..sizes()
    };
    let with = PlacementConfig {
        mtp: true,
        kv_cache: KvCache::F32,
        context: 1 << 18,
        ..config(GIB * 11 / 2)
    };
    assert_eq!(
        Plan::new(&config(GIB * 11 / 2), &sizes, None)
            .unwrap()
            .cpu_expert_layers,
        2
    );
    let plan = Plan::new(&with, &sizes, None).unwrap();
    assert_eq!(plan.cpu_expert_layers, 3);
    assert_eq!(plan.fixed, 2 * GIB + RUNTIME + GIB * 3 / 4);
}

#[test]
fn the_cache_type_sizes_the_cache_and_f16_is_for_a_gpu() {
    assert_eq!(KvCache::parse("auto").unwrap(), KvCache::Auto);
    assert_eq!(KvCache::parse("f16").unwrap(), KvCache::F16);
    assert!(KvCache::parse("bf16").is_err());
    use crate::tensor::DType;
    assert_eq!(KvCache::Auto.dtype(true).unwrap(), DType::F16);
    assert_eq!(KvCache::Auto.dtype(false).unwrap(), DType::F32);
    assert!(KvCache::F16.dtype(false).is_err());
    assert_eq!(KvCache::parse("fp8").unwrap().dtype(true).unwrap(), DType::F8E4M3);
    assert!(KvCache::Fp8.dtype(false).is_err());
    // The last layer's cache, 1 GB at f32 for the context: at f16 half a GB, so the device holds the last two layers.
    let sizes = ModelSizes {
        layer_kv_per_token: vec![0, 0, 0, 1 << 10],
        ..sizes()
    };
    let at = |kv_cache| PlacementConfig {
        kv_cache,
        context: 1 << 20,
        second_device: Some("cuda:1".to_string()),
        ..config(GIB * 4 + RUNTIME)
    };
    let f32 = Plan::split(&at(KvCache::F32), &sizes, None, Some(8 * GIB)).unwrap();
    let f16 = Plan::split(&at(KvCache::F16), &sizes, None, Some(8 * GIB)).unwrap();
    assert_eq!((f32.second_layers, f16.second_layers), (3, 2));
}

#[test]
fn a_gpu_that_shares_the_ram_holds_the_model_whole_or_refuses_it() {
    let shared = PlacementConfig {
        prefill_chunk: 0,
        reserve: GIB,
        ..PlacementConfig::default()
    };
    // 2 GB of dense weights, 4 of experts and the run's own.
    let need = 6 * GIB + RUNTIME;
    let plan = Plan::shared(&shared, &sizes(), Some(need + GIB), Some(need)).unwrap();
    assert_eq!((plan.cpu_expert_layers, plan.host_experts, plan.prompt_copy), (0, 0, 0));
    assert_eq!(plan.fixed + plan.device_experts, need);
    // A little more than the system has available is had by compressing others' pages; more is refused.
    Plan::shared(&shared, &sizes(), Some(need + GIB), Some(need - SHARED_SLACK)).unwrap();
    let err = Plan::shared(&shared, &sizes(), Some(need + GIB), Some(need - SHARED_SLACK - 1))
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("needs 6.2 GB") && err.contains("4.7 GB of RAM available"),
        "{err}"
    );
    // The working set bounds it as any GPU's memory does, and a budget given wins.
    Plan::shared(&shared, &sizes(), Some(need), Some(64 * GIB)).unwrap_err();
    let given = PlacementConfig {
        device_memory: Some(need),
        ..shared
    };
    Plan::shared(&given, &sizes(), None, None).unwrap();
}
