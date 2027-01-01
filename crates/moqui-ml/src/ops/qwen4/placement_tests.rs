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
fn a_busy_vulkan_peer_only_falls_back_to_ram_for_an_automatic_split() {
    let mut two = PlacementConfig {
        device: "vulkan:0".into(),
        second_device: Some("vulkan:1".into()),
        auto_vulkan_second: true,
        ..config(GIB * 7 / 2 + RUNTIME)
    };
    let mut sizes = sizes();
    sizes.cpu_prompts.fill(true);
    let split = Plan::split(&two, &sizes, None, Some(4 * GIB)).unwrap();
    assert_eq!((split.second_layers, split.cpu_expert_layers), (2, 0));
    let single = Plan::split(&two, &sizes, None, Some(GIB)).unwrap();
    assert_eq!((single.second_layers, single.cpu_expert_layers), (0, 3));
    assert_eq!(single.second_budget, 0);
    two.auto_vulkan_second = false;
    assert!(Plan::split(&two, &sizes, None, Some(GIB)).is_err());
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
        contexts: Some(2),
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
    assert_eq!(fixed(&two) - fixed(&one), GIB + 100 * 4);
    // one for each draft more, with the block
    let drafting = |contexts: usize, drafts: usize| PlacementConfig {
        contexts: Some(contexts),
        mtp: true,
        drafts,
        ..one.clone()
    };
    for drafts in [1, 3] {
        let more = fixed(&drafting(2, drafts)) - fixed(&drafting(1, drafts));
        assert_eq!(more, GIB + 100 * (4 + drafts as u64));
    }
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

/// [`sizes`] with a cache of 1 KB a token in the last layer (1 GB for a context of 1M tokens at f32) and a recurrent
/// state of a quarter GB in the first.
fn with_cache() -> ModelSizes {
    ModelSizes {
        kv_per_token: 1 << 10,
        layer_kv_per_token: vec![0, 0, 0, 1 << 10],
        state: GIB / 4,
        layer_state: vec![GIB / 4, 0, 0, 0],
        ..sizes()
    }
}

/// A config with no contexts set (the plan chooses), the cache at f32 for a context of 1M tokens, and no reserve for
/// other models (the tests of the reserve give one).
fn auto(device_memory: u64) -> PlacementConfig {
    PlacementConfig {
        contexts: None,
        reserve_others: 0,
        context: 1 << 20,
        kv_cache: KvCache::F32,
        ..config(device_memory)
    }
}

#[test]
fn contexts_not_set_are_chosen_from_what_the_weights_leave_free() {
    // 2 GB dense and 4 GB of experts; a context's cache is 1 GB, and one past the first also keeps four states of a
    // quarter GB for a batched step: 12 GB holds the weights, the first context (1.25 GB with its state) and two more
    // of 2 GB, not a third.
    let plan = Plan::new(&auto(12 * GIB + RUNTIME), &with_cache(), None).unwrap();
    assert_eq!((plan.contexts, plan.contexts_chosen), (3, true));
    assert_eq!(plan.cpu_expert_layers, 0);
    assert_eq!(plan.cache, 3 * GIB);
    assert!(plan.fixed + plan.device_experts <= plan.budget);
    assert!(
        plan.describe()
            .contains("3 contexts (chosen: a 4th would move experts off the GPU)"),
        "{}",
        plan.describe()
    );
    // A number set is kept, and not said to be chosen.
    let set = PlacementConfig {
        contexts: Some(2),
        ..auto(12 * GIB + RUNTIME)
    };
    let plan = Plan::new(&set, &with_cache(), None).unwrap();
    assert_eq!((plan.contexts, plan.contexts_chosen), (2, false));
}

#[test]
fn chosen_contexts_never_push_experts_off_the_device() {
    // 6.25 GB: with one context (3.25 GB with the dense weights) there is room for the last two layers' experts and
    // to copy one up, the first two on the CPU; a second context's 2 GB would push them off, so one it is.
    let plan = Plan::new(&auto(GIB * 25 / 4 + RUNTIME), &with_cache(), None).unwrap();
    let one = PlacementConfig {
        contexts: Some(1),
        ..auto(GIB * 25 / 4 + RUNTIME)
    };
    let alone = Plan::new(&one, &with_cache(), None).unwrap();
    assert_eq!((plan.cpu_expert_layers, alone.cpu_expert_layers), (2, 2));
    assert_eq!((plan.contexts, plan.contexts_chosen), (1, true));
}

#[test]
fn chosen_contexts_are_at_most_eight_and_at_least_one() {
    // No cache and no state: every context is free, and eight is the most chosen.
    let plan = Plan::new(&auto(64 * GIB), &sizes(), None).unwrap();
    assert_eq!(plan.contexts, MAX_AUTO_CONTEXTS);
    // With every layer's experts held on the CPU by the config, the contexts still fit within the budget beside the
    // room to copy a layer up: two of them in 6.5 GB (3.25 + 2 + 1), not three.
    let fixed = PlacementConfig {
        cpu_expert_layers: Some(4),
        ..auto(GIB * 13 / 2 + RUNTIME)
    };
    let plan = Plan::new(&fixed, &with_cache(), None).unwrap();
    assert!(plan.fixed + plan.prompt_copy <= plan.budget, "{plan:?}");
    assert_eq!(plan.contexts, 2);
    // Too small for one context: the plan's own refusal, with its numbers.
    let err = Plan::new(&auto(2 * GIB), &with_cache(), None).unwrap_err().to_string();
    assert!(err.contains("of the device's memory"), "{err}");
}

/// What a model that lends a context for minutes asks: two also where experts leave the device for the second, more only where
/// they cost nothing, and one where two do not fit at all.
#[test]
fn the_fewest_contexts_are_held_where_they_fit() {
    let least = |budget: u64, contexts_least: usize| {
        let config = PlacementConfig {
            contexts_least,
            ..auto(budget)
        };
        Plan::new(&config, &with_cache(), None).map(|plan| (plan.contexts, plan.cpu_expert_layers))
    };
    // the budgets where one context is chosen since a second would push experts off
    let tight: Vec<u64> = (12..80)
        .map(|n| n * GIB / 4 + RUNTIME)
        .filter(|budget| matches!(least(*budget, 1), Ok((1, _))))
        .collect();
    let two: Vec<_> = tight
        .iter()
        .filter(|budget| least(**budget, 2).unwrap().0 == 2)
        .collect();
    assert!(!two.is_empty());
    for budget in &tight {
        let ((_, one), (contexts, layers)) = (least(*budget, 1).unwrap(), least(*budget, 2).unwrap());
        assert!(contexts <= 2 && layers >= one, "{budget}");
    }
    assert_eq!(
        least(64 * GIB, 2).unwrap(),
        least(64 * GIB, 1).unwrap(),
        "with room for more it changes nothing"
    );
}

#[test]
fn on_two_gpus_the_chosen_contexts_move_no_layer_to_the_second() {
    // Each context's cache is the last layer's, on the device; its states the first layer's, on the second GPU. Two
    // contexts fit with the same layers on each GPU (the device then full); a third would move a layer to the second
    // GPU, which a chosen context never does: two.
    let two = PlacementConfig {
        second_device: Some("cuda:1".to_string()),
        ..auto(GIB * 11 / 2 + RUNTIME)
    };
    let one = Plan::split(
        &PlacementConfig {
            contexts: Some(1),
            ..two.clone()
        },
        &with_cache(),
        None,
        Some(8 * GIB),
    )
    .unwrap();
    let plan = Plan::split(&two, &with_cache(), None, Some(8 * GIB)).unwrap();
    assert_eq!((plan.contexts, plan.contexts_chosen), (2, true));
    assert_eq!(plan.contexts_limit, Some(ContextsLimit::LayerToSecond));
    assert_eq!((one.second_layers, plan.second_layers), (2, 2));
    assert!(plan.second_used <= plan.second_budget);
    assert_eq!(plan.second_budget, 8 * GIB - two.reserve);
    // Three set by the operator move the third layer over: a set number is not held to the rule.
    let three = PlacementConfig {
        contexts: Some(3),
        ..two
    };
    assert_eq!(
        Plan::split(&three, &with_cache(), None, Some(8 * GIB))
            .unwrap()
            .second_layers,
        3
    );
}

#[test]
fn chosen_contexts_leave_each_gpu_its_reserve_for_the_other_models() {
    // One GPU of 12 GB: three contexts with no reserve (11.25 GB used), two when a GB is kept for other models, and
    // one, never held to the reserve, when it keeps 8.
    let at = |reserve_others: u64| PlacementConfig {
        reserve_others,
        ..auto(12 * GIB + RUNTIME)
    };
    let contexts = |c: &PlacementConfig| Plan::new(c, &with_cache(), None).unwrap().contexts;
    assert_eq!(contexts(&at(0)), 3);
    assert_eq!(contexts(&at(GIB)), 2);
    let kept = Plan::new(&at(RESERVE_OTHERS), &with_cache(), None).unwrap();
    // one context is not held to the reserve, so none is said kept: why no second is
    assert_eq!((kept.contexts, kept.reserve_others), (1, 0));
    assert_eq!(kept.contexts_limit, Some(ContextsLimit::Reserve(RESERVE_OTHERS)));
    assert!(
        kept.describe()
            .contains("1 context (chosen: a second would leave less than the 8.0 GiB kept for other models on a GPU)"),
        "{}",
        kept.describe()
    );
    // with two, what was kept is said, and what is free on the GPU
    let two_kept = Plan::new(&at(GIB), &with_cache(), None).unwrap();
    assert_eq!((two_kept.contexts, two_kept.reserve_others), (2, GIB));
    assert_eq!(two_kept.device_free(), GIB * 11 / 4);
    let text = two_kept.describe();
    assert!(
        text.contains("2.8 GiB free") && text.contains("1.0 GiB a GPU kept for other models"),
        "{text}"
    );
    // On two GPUs the second keeps its reserve too. With one context the device (7 GB) holds the last three layers
    // and the second GPU (2.75 GB) the first; a second context fits both with the same layers (a quarter GB left on
    // the device, none on the second), so a quarter GB kept for other models leaves one.
    let two = |reserve_others: u64| PlacementConfig {
        second_device: Some("cuda:1".to_string()),
        reserve_others,
        ..auto(7 * GIB + RUNTIME)
    };
    let second = |c: &PlacementConfig| Plan::split(c, &with_cache(), None, Some(GIB * 13 / 4)).unwrap();
    let roomy = second(&two(0));
    assert_eq!((roomy.contexts, roomy.second_layers), (2, 1));
    let held = second(&two(GIB / 4));
    assert_eq!(held.contexts, 1, "the second GPU's reserve");
    assert_eq!(held.contexts_limit, Some(ContextsLimit::Reserve(GIB / 4)));
    assert_eq!(held.second_free(), Some(GIB));
    // Contexts the operator sets are not held to it.
    let set = PlacementConfig {
        contexts: Some(2),
        ..at(RESERVE_OTHERS)
    };
    let plan = Plan::new(&set, &with_cache(), None).unwrap();
    assert_eq!((plan.contexts, plan.reserve_others), (2, 0));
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

#[test]
fn on_a_gpu_that_shares_the_ram_the_chosen_contexts_fit_beside_the_whole_model() {
    // The whole model (6 GB with the first context's 1.25) and 2 GB a context past the first: 10 GB holds two.
    let plan = Plan::shared(&auto(10 * GIB + RUNTIME), &with_cache(), None, None).unwrap();
    assert_eq!((plan.contexts, plan.contexts_chosen), (2, true));
    assert_eq!((plan.cpu_expert_layers, plan.cache), (0, 2 * GIB));
    assert!(plan.fixed + plan.device_experts <= plan.budget);
}

/// The working area holds a prompt's chunk and every context's pending token and drafts stepped beside it (a prompt run
/// a piece a step); a chunk of 0, a prompt run whole, counts none.
#[test]
fn the_working_area_holds_a_chunk_and_each_contexts_step_beside_it() {
    let at = |chunk: usize, contexts: usize| {
        let config = PlacementConfig {
            prefill_chunk: chunk,
            contexts: Some(contexts),
            ..config(64 * GIB)
        };
        Plan::new(&config, &sizes(), None).unwrap().fixed
    };
    let rows = 1 + super::super::context::MAX_DRAFTS as u64;
    assert_eq!(at(512, 1) - at(0, 1), WORK_PER_TOKEN * (512 + rows));
    assert_eq!(at(512, 4) - at(512, 1), WORK_PER_TOKEN * 3 * rows);
    // CUDA's pool holds more than is in use once calls share a step
    let on = |device: &str, contexts: usize| {
        let config = PlacementConfig {
            device: device.to_string(),
            ..config(64 * GIB)
        };
        working_bytes(&config, contexts)
    };
    assert_eq!(on("cuda:0", 1), on("vulkan:0", 1));
    assert_eq!(on("cuda:0", 2), on("vulkan:0", 2) + POOL_SLACK);
}

/// A tower of a quarter of a GiB: 1.0 with the largest image.
fn seeing(config: PlacementConfig) -> PlacementConfig {
    PlacementConfig {
        vision: Some(VisionSizes { weights: GIB / 4 }),
        ..config
    }
}

fn vision_place(plan: &Plan) -> &VisionPlace {
    &plan.vision.as_ref().expect("a tower").0
}

#[test]
fn a_vulkan_peer_keeps_the_tower_only_when_it_holds_decoder_layers() {
    let place = |budget, auto_vulkan_second| {
        let gpu = seeing(PlacementConfig {
            device: "vulkan:0".into(),
            second_device: Some("vulkan:1".into()),
            auto_vulkan_second,
            ..config(budget)
        });
        Plan::split(&gpu, &sizes(), None, Some(16 * GIB))
            .unwrap()
            .with_vision(&gpu, &sizes(), false)
    };
    for auto in [true, false] {
        let single = place(16 * GIB, auto);
        assert_eq!(single.second_layers, 0);
        assert_eq!(*vision_place(&single), VisionPlace::Kept("vulkan:0".into()));
        let split = place(GIB * 7 / 2 + RUNTIME, auto);
        assert_eq!(split.second_layers, 2);
        assert_eq!(*vision_place(&split), VisionPlace::Kept("vulkan:1".into()));
    }
}

#[test]
fn the_vision_tower_takes_only_what_the_decoder_leaves() {
    let two = seeing(PlacementConfig {
        second_device: Some("cuda:1".to_string()),
        ..config(GIB * 7 / 2 + RUNTIME)
    });
    let plan = |config: &PlacementConfig, second| {
        let text = Plan::split(config, &sizes(), None, Some(second)).unwrap();
        let both = text.clone().with_vision(config, &sizes(), false);
        // the decoder is where it was
        assert_eq!(
            (both.second_layers, both.cpu_expert_layers, both.contexts),
            (text.second_layers, text.cpu_expert_layers, text.contexts)
        );
        both
    };
    // the second GPU has room beside its layers
    let kept = plan(&two, 5 * GIB);
    assert_eq!(*vision_place(&kept), VisionPlace::Kept("cuda:1".to_string()));
    assert!(
        kept.describe().ends_with("; the vision tower on cuda:1 (0.2 GiB)"),
        "{}",
        kept.describe()
    );
    // it does not, nor the device: in RAM, and copied to the device
    let copied = plan(&two, GIB * 7 / 2);
    assert!(
        matches!(vision_place(&copied), VisionPlace::Copied { device, .. } if *device == two.device),
        "{copied:?}"
    );
    // a device with room to spare keeps it
    let roomy = seeing(config(8 * GIB));
    let plan = Plan::new(&roomy, &sizes(), None)
        .unwrap()
        .with_vision(&roomy, &sizes(), false);
    assert_eq!(*vision_place(&plan), VisionPlace::Kept(roomy.device.clone()));
}

#[test]
fn an_image_on_a_full_gpu_moves_the_layers_it_needs_and_the_plan_says_so() {
    // every expert on the device and nothing to spare: the room comes of the first two layers'
    let full = seeing(PlacementConfig {
        reserve: 0,
        ..config(6 * GIB + RUNTIME)
    });
    let plan = Plan::new(&full, &sizes(), None)
        .unwrap()
        .with_vision(&full, &sizes(), false);
    assert!(
        matches!(vision_place(&plan), VisionPlace::Copied { moves: 2, .. }),
        "{plan:?}"
    );
    assert!(
        plan.describe().contains("moves the experts of 2 layers to RAM"),
        "{}",
        plan.describe()
    );
    // a GPU that shares the RAM has nowhere to copy from, and a model on the CPU no GPU
    let shared = Plan::new(&full, &sizes(), None)
        .unwrap()
        .with_vision(&full, &sizes(), true);
    assert_eq!(*vision_place(&shared), VisionPlace::Cpu);
    // no tower, no word of one
    let blind = Plan::new(&config(8 * GIB), &sizes(), None).unwrap();
    assert!(blind.vision_text().is_none() && !blind.describe().contains("vision"));
}
