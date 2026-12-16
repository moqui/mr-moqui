/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// Generated from the component templates of WebrootVue.qvt.js; do not edit. Make it again with
//   UPDATE_GOLDEN=1 cargo test -p moqui-core --lib client_components_are_precompiled
// qvt.applyRenders uses an entry only while its hash matches the template (plans/archive/QvtServerStatic.md, Page build).
(function (moqui) {
    "use strict";
    moqui.qvtRenders = Object.assign(moqui.qvtRenders || {}, {
        "m-appearance-dialog": { hash: "f6f93a17", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, resolveComponent: _resolveComponent, createVNode: _createVNode, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, renderList: _renderList, Fragment: _Fragment, normalizeStyle: _normalizeStyle, normalizeClass: _normalizeClass, createBlock: _createBlock, createTextVNode: _createTextVNode, withCtx: _withCtx, mergeProps: _mergeProps, resolveDirective: _resolveDirective, withDirectives: _withDirectives } = Vue

            return function render(_ctx, _cache) {
              const _component_q_btn_toggle = _resolveComponent("q-btn-toggle")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_select = _resolveComponent("q-select")
              const _component_q_toggle = _resolveComponent("q-toggle")
              const _component_m_dialog = _resolveComponent("m-dialog")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_openBlock(), _createBlock(_component_m_dialog, {
                "model-value": _ctx.$root.appearanceShow,
                "onUpdate:modelValue": $event => (_ctx.$root.appearanceShow = $event),
                id: "m-appearance",
                title: _ctx.labels.appearance,
                width: "560"
              }, {
                default: _withCtx(() => [
                  _createElementVNode("div", { class: "q-gutter-y-md" }, [
                    (_ctx.allowed('QUASAR_DARK'))
                      ? (_openBlock(), _createElementBlock("div", { key: 0 }, [
                          _createElementVNode("div", { class: "text-subtitle2 q-mb-xs" }, _toDisplayString(_ctx.labels.appearanceMode), 1),
                          _createVNode(_component_q_btn_toggle, {
                            "model-value": _ctx.darkMode,
                            "onUpdate:modelValue": _ctx.setDark,
                            "no-caps": "",
                            unelevated: "",
                            "toggle-color": "primary",
                            class: "m-appearance-toggle",
                            options: [{label:_ctx.labels.modeLight,value:false,icon:'light_mode'},{label:_ctx.labels.modeDark,value:true,icon:'dark_mode'},{label:_ctx.labels.modeAuto,value:'auto',icon:'brightness_auto'}]
                          }, null, 8, ["model-value", "onUpdate:modelValue", "options"])
                        ]))
                      : _createCommentVNode("", true),
                    (_ctx.schemes.length && _ctx.allowed('THEME_COLOR_SCHEME'))
                      ? (_openBlock(), _createElementBlock("div", { key: 1 }, [
                          _createElementVNode("div", { class: "text-subtitle2 q-mb-xs" }, _toDisplayString(_ctx.labels.colorScheme), 1),
                          _createElementVNode("div", { class: "m-appearance-schemes" }, [
                            (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.schemes, (scheme) => {
                              return (_openBlock(), _createElementBlock("button", {
                                key: scheme.id,
                                type: "button",
                                class: _normalizeClass(["m-appearance-scheme", {'m-appearance-scheme--on': scheme.id === _ctx.schemeId}]),
                                "aria-pressed": scheme.id === _ctx.schemeId ? 'true' : 'false',
                                onClick: $event => (_ctx.set('THEME_COLOR_SCHEME', scheme.id))
                              }, [
                                (_openBlock(), _createElementBlock(_Fragment, null, _renderList(['light','dark'], (mode) => {
                                  return _createElementVNode("span", {
                                    key: mode,
                                    class: "m-appearance-swatches",
                                    style: _normalizeStyle({background: _ctx.swatch(scheme, mode, 'page-bg')})
                                  }, [
                                    _createElementVNode("span", {
                                      style: _normalizeStyle({background: _ctx.swatch(scheme, mode, 'panel-bg'), color: _ctx.swatch(scheme, mode, 'text')})
                                    }, "Aa", 4),
                                    _createElementVNode("span", {
                                      style: _normalizeStyle({background: _ctx.swatch(scheme, mode, 'primary')})
                                    }, null, 4)
                                  ], 4)
                                }), 64)),
                                _createElementVNode("span", { class: "m-appearance-scheme-label" }, _toDisplayString(scheme.description), 1)
                              ], 10, ["aria-pressed", "onClick"]))
                            }), 128))
                          ])
                        ]))
                      : _createCommentVNode("", true),
                    (_ctx.accentRoles.length)
                      ? (_openBlock(), _createElementBlock("div", { key: 2 }, [
                          _createElementVNode("div", { class: "text-subtitle2 q-mb-xs" }, _toDisplayString(_ctx.labels.accentColor), 1),
                          _createElementVNode("div", { class: "row items-center q-gutter-x-md" }, [
                            (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.accentRoles, (accent) => {
                              return (_openBlock(), _createElementBlock("label", {
                                key: accent.key,
                                class: "row items-center q-gutter-x-xs"
                              }, [
                                _createElementVNode("input", {
                                  type: "color",
                                  class: "m-appearance-color",
                                  value: _ctx.accentInput(accent),
                                  onChange: $event => (_ctx.set(accent.key, $event.target.value)),
                                  "aria-label": _ctx.labels.accentColor + ' ' + accent.label
                                }, null, 40, ["value", "onChange", "aria-label"]),
                                _createElementVNode("span", { class: "text-caption" }, _toDisplayString(accent.label), 1)
                              ]))
                            }), 128)),
                            (_ctx.accentRoles.some((accent) => _ctx.value(accent.key)))
                              ? (_openBlock(), _createBlock(_component_q_btn, {
                                  key: 0,
                                  flat: "",
                                  dense: "",
                                  "no-caps": "",
                                  label: _ctx.labels.schemeColor,
                                  onClick: $event => (_ctx.accentRoles.forEach((accent) => _ctx.set(accent.key, '')))
                                }, null, 8, ["label", "onClick"]))
                              : _createCommentVNode("", true)
                          ])
                        ]))
                      : _createCommentVNode("", true),
                    (_ctx.fonts.length && _ctx.fontRoles.length)
                      ? (_openBlock(), _createElementBlock("div", { key: 3 }, [
                          _createElementVNode("div", { class: "text-subtitle2 q-mb-xs" }, _toDisplayString(_ctx.labels.fonts), 1),
                          _createElementVNode("div", { class: "row q-col-gutter-sm" }, [
                            (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.fontRoles, (role) => {
                              return (_openBlock(), _createElementBlock("div", {
                                key: role.key,
                                class: "col-12 col-sm-4"
                              }, [
                                _createVNode(_component_q_select, {
                                  dense: "",
                                  outlined: "",
                                  "emit-value": "",
                                  "map-options": "",
                                  label: role.label,
                                  options: role.options,
                                  "model-value": _ctx.value(role.key),
                                  "onUpdate:modelValue": $event => (_ctx.set(role.key, $event))
                                }, {
                                  option: _withCtx((scope) => [
                                    _createVNode(_component_q_item, _mergeProps({ ref_for: true }, scope.itemProps), {
                                      default: _withCtx(() => [
                                        _createVNode(_component_q_item_section, {
                                          style: _normalizeStyle({fontFamily: scope.opt.family || null})
                                        }, {
                                          default: _withCtx(() => [
                                            _createTextVNode(_toDisplayString(scope.opt.label), 1)
                                          ]),
                                          _: 2
                                        }, 1032, ["style"])
                                      ]),
                                      _: 2
                                    }, 1040)
                                  ]),
                                  _: 1
                                }, 8, ["label", "options", "model-value", "onUpdate:modelValue"])
                              ]))
                            }), 128))
                          ]),
                          (_ctx.fontsRemote)
                            ? (_openBlock(), _createElementBlock("div", {
                                key: 0,
                                class: "text-caption m-muted q-mt-xs",
                                id: "m-appearance-fonts-remote"
                              }, _toDisplayString(_ctx.labels.fontsRemote), 1))
                            : _createCommentVNode("", true)
                        ]))
                      : _createCommentVNode("", true),
                    (_ctx.sizeRoles.length)
                      ? (_openBlock(), _createElementBlock("div", { key: 4 }, [
                          _createElementVNode("div", { class: "text-subtitle2 q-mb-xs" }, _toDisplayString(_ctx.labels.textSize), 1),
                          (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.sizeRoles, (size) => {
                            return (_openBlock(), _createElementBlock("div", {
                              key: size.key,
                              class: "q-mb-xs"
                            }, [
                              _createElementVNode("div", { class: "text-caption" }, _toDisplayString(size.label), 1),
                              _createVNode(_component_q_btn_toggle, {
                                "model-value": _ctx.value(size.key) || '1',
                                "onUpdate:modelValue": $event => (_ctx.set(size.key, $event === '1' ? '' : $event)),
                                dense: "",
                                "no-caps": "",
                                unelevated: "",
                                "toggle-color": "primary",
                                options: _ctx.sizeOptions
                              }, null, 8, ["model-value", "onUpdate:modelValue", "options"])
                            ]))
                          }), 128))
                        ]))
                      : _createCommentVNode("", true),
                    _createElementVNode("div", { class: "row q-col-gutter-md" }, [
                      (_ctx.allowed('SHELL_DENSITY'))
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 0,
                            class: "col-12 col-sm-6"
                          }, [
                            _createElementVNode("div", { class: "text-subtitle2 q-mb-xs" }, _toDisplayString(_ctx.labels.density), 1),
                            _createVNode(_component_q_btn_toggle, {
                              "model-value": _ctx.density,
                              "onUpdate:modelValue": _ctx.setDensity,
                              dense: "",
                              "no-caps": "",
                              unelevated: "",
                              "toggle-color": "primary",
                              options: [{label:_ctx.labels.densityComfortable,value:'comfortable'},{label:_ctx.labels.densityCompact,value:'compact'}]
                            }, null, 8, ["model-value", "onUpdate:modelValue", "options"])
                          ]))
                        : _createCommentVNode("", true),
                      (_ctx.allowed('THEME_RADIUS'))
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 1,
                            class: "col-12 col-sm-6"
                          }, [
                            _createElementVNode("div", { class: "text-subtitle2 q-mb-xs" }, _toDisplayString(_ctx.labels.corners), 1),
                            _createVNode(_component_q_btn_toggle, {
                              "model-value": _ctx.value('THEME_RADIUS'),
                              "onUpdate:modelValue": $event => (_ctx.set('THEME_RADIUS', $event)),
                              dense: "",
                              "no-caps": "",
                              unelevated: "",
                              "toggle-color": "primary",
                              options: [{label:_ctx.labels.cornersDefault,value:''},{label:_ctx.labels.cornersSquare,value:'square'},{label:_ctx.labels.cornersRound,value:'round'}]
                            }, null, 8, ["model-value", "onUpdate:modelValue", "options"])
                          ]))
                        : _createCommentVNode("", true),
                      (_ctx.allowed('THEME_MOTION'))
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 2,
                            class: "col-12 col-sm-6"
                          }, [
                            _createElementVNode("div", { class: "text-subtitle2 q-mb-xs" }, _toDisplayString(_ctx.labels.motion), 1),
                            _createVNode(_component_q_btn_toggle, {
                              "model-value": _ctx.value('THEME_MOTION'),
                              "onUpdate:modelValue": $event => (_ctx.set('THEME_MOTION', $event)),
                              dense: "",
                              "no-caps": "",
                              unelevated: "",
                              "toggle-color": "primary",
                              options: [{label:_ctx.labels.motionAuto,value:''},{label:_ctx.labels.motionReduce,value:'reduce'},{label:_ctx.labels.motionFull,value:'full'}]
                            }, null, 8, ["model-value", "onUpdate:modelValue", "options"])
                          ]))
                        : _createCommentVNode("", true),
                      (_ctx.allowed('THEME_LINE_HEIGHT') || _ctx.allowed('THEME_LINKS_UNDERLINE'))
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 3,
                            class: "col-12 col-sm-6"
                          }, [
                            _createElementVNode("div", { class: "text-subtitle2 q-mb-xs" }, _toDisplayString(_ctx.labels.readability), 1),
                            (_ctx.allowed('THEME_LINE_HEIGHT'))
                              ? (_openBlock(), _createElementBlock(_Fragment, { key: 0 }, [
                                  _createVNode(_component_q_toggle, {
                                    dense: "",
                                    label: _ctx.labels.lineRelaxed,
                                    "model-value": _ctx.value('THEME_LINE_HEIGHT') === 'relaxed',
                                    "onUpdate:modelValue": $event => (_ctx.set('THEME_LINE_HEIGHT', $event ? 'relaxed' : ''))
                                  }, null, 8, ["label", "model-value", "onUpdate:modelValue"]),
                                  _createElementVNode("br")
                                ], 64))
                              : _createCommentVNode("", true),
                            (_ctx.allowed('THEME_LINKS_UNDERLINE'))
                              ? (_openBlock(), _createBlock(_component_q_toggle, {
                                  key: 1,
                                  dense: "",
                                  label: _ctx.labels.linksUnderline,
                                  "model-value": _ctx.value('THEME_LINKS_UNDERLINE') === 'true',
                                  "onUpdate:modelValue": $event => (_ctx.set('THEME_LINKS_UNDERLINE', $event ? 'true' : ''))
                                }, null, 8, ["label", "model-value", "onUpdate:modelValue"]))
                              : _createCommentVNode("", true)
                          ]))
                        : _createCommentVNode("", true)
                    ]),
                    (_ctx.allowed('TUI_KEYS'))
                      ? (_openBlock(), _createElementBlock("div", {
                          key: 5,
                          id: "m-appearance-terminal-keys"
                        }, [
                          _createElementVNode("div", { class: "text-subtitle2 q-mb-xs" }, _toDisplayString(_ctx.labels.terminalKeys), 1),
                          _createVNode(_component_q_btn_toggle, {
                            "model-value": _ctx.terminalKeys,
                            "onUpdate:modelValue": _ctx.setTerminalKeys,
                            dense: "",
                            "no-caps": "",
                            unelevated: "",
                            "toggle-color": "primary",
                            options: [{label:_ctx.labels.keysModern,value:'modern'},{label:_ctx.labels.keysClassic,value:'classic'}]
                          }, null, 8, ["model-value", "onUpdate:modelValue", "options"]),
                          _createElementVNode("div", { class: "text-caption m-muted q-mt-xs" }, _toDisplayString(_ctx.labels.terminalKeysHint), 1)
                        ]))
                      : _createCommentVNode("", true),
                    _createElementVNode("div", { class: "row justify-between items-center" }, [
                      _createVNode(_component_q_btn, {
                        flat: "",
                        dense: "",
                        "no-caps": "",
                        color: "negative",
                        label: _ctx.labels.resetDefaults,
                        onClick: _ctx.reset
                      }, null, 8, ["label", "onClick"]),
                      _withDirectives(_createVNode(_component_q_btn, {
                        unelevated: "",
                        "no-caps": "",
                        color: "primary",
                        label: _ctx.labels.done
                      }, null, 8, ["label"]), [
                        [_directive_close_popup]
                      ])
                    ])
                  ])
                ]),
                _: 1
              }, 8, ["model-value", "onUpdate:modelValue", "title"]))
            }
        } },
        "m-assist-body": { hash: "5a73eb45", make: function (Vue) {
            const { openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, resolveComponent: _resolveComponent, createVNode: _createVNode, createBlock: _createBlock, toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, withCtx: _withCtx, resolveDirective: _resolveDirective, withDirectives: _withDirectives, renderList: _renderList, Fragment: _Fragment, normalizeClass: _normalizeClass, createElementVNode: _createElementVNode, withModifiers: _withModifiers, withKeys: _withKeys } = Vue

            return function render(_ctx, _cache) {
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_select = _resolveComponent("q-select")
              const _component_q_space = _resolveComponent("q-space")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_circular_progress = _resolveComponent("q-circular-progress")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_menu = _resolveComponent("q-menu")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_badge = _resolveComponent("q-badge")
              const _component_q_toggle = _resolveComponent("q-toggle")
              const _component_q_btn_toggle = _resolveComponent("q-btn-toggle")
              const _component_q_spinner_dots = _resolveComponent("q-spinner-dots")
              const _component_q_chip = _resolveComponent("q-chip")
              const _component_q_separator = _resolveComponent("q-separator")
              const _component_m_assist_history = _resolveComponent("m-assist-history")
              const _component_m_assist_tasks = _resolveComponent("m-assist-tasks")
              const _component_m_assist_memory = _resolveComponent("m-assist-memory")
              const _component_m_assist_skills = _resolveComponent("m-assist-skills")
              const _component_m_assist_skill_editor = _resolveComponent("m-assist-skill-editor")
              const _component_m_assist_constitution = _resolveComponent("m-assist-constitution")
              const _component_m_assist_thread = _resolveComponent("m-assist-thread")
              const _component_m_assist_card = _resolveComponent("m-assist-card")
              const _component_m_assist_composer = _resolveComponent("m-assist-composer")
              const _component_m_reference_dialog = _resolveComponent("m-reference-dialog")
              const _component_m_assist_settings = _resolveComponent("m-assist-settings")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_openBlock(), _createElementBlock("div", {
                class: _normalizeClass(["m-assist-body column no-wrap fit", {'m-assist-floated': _ctx.floated}]),
                "data-assist-self": "assist",
                onKeydown: _ctx.onKey,
                onKeyup: _ctx.onKeyUp
              }, [
                (!_ctx.phone && !_ctx.floated)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 0,
                      class: "m-assist-resize",
                      onMousedown: _ctx.startResize,
                      "aria-hidden": "true"
                    }, null, 40, ["onMousedown"]))
                  : _createCommentVNode("", true),
                _createElementVNode("div", { class: "row items-center no-wrap q-px-sm q-py-xs m-assist-header" }, [
                  _createVNode(_component_q_icon, {
                    name: "sym_o_auto_awesome",
                    size: "sm",
                    class: "q-mr-xs text-primary"
                  }),
                  (_ctx.agentOptions.length > 1)
                    ? (_openBlock(), _createBlock(_component_q_select, {
                        key: 0,
                        "model-value": _ctx.convo.agentId || _ctx.s.agentId,
                        "onUpdate:modelValue": _ctx.setAgent,
                        options: _ctx.agentOptions,
                        "emit-value": "",
                        "map-options": "",
                        dense: "",
                        borderless: "",
                        "options-dense": "",
                        class: "m-assist-agent",
                        for: "m-assist-agent",
                        "aria-label": _ctx.labels.agent
                      }, null, 8, ["model-value", "onUpdate:modelValue", "options", "aria-label"]))
                    : (_openBlock(), _createElementBlock("div", {
                        key: 1,
                        class: "text-subtitle2 text-weight-medium ellipsis"
                      }, _toDisplayString(_ctx.agent.name || _ctx.labels.assist), 1)),
                  _createVNode(_component_q_space),
                  (_ctx.tierOptions.length > 1)
                    ? (_openBlock(), _createBlock(_component_q_select, {
                        key: 2,
                        "model-value": _ctx.s.tier || _ctx.tiers[0],
                        "onUpdate:modelValue": _ctx.setTier,
                        options: _ctx.tierOptions,
                        "emit-value": "",
                        "map-options": "",
                        dense: "",
                        borderless: "",
                        "options-dense": "",
                        class: "m-assist-tier",
                        id: "m-assist-tier",
                        "aria-label": _ctx.labels.tier
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_tooltip, null, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.labels.tier), 1)
                            ]),
                            _: 1
                          })
                        ]),
                        _: 1
                      }, 8, ["model-value", "onUpdate:modelValue", "options", "aria-label"]))
                    : _createCommentVNode("", true),
                  (_ctx.meter)
                    ? (_openBlock(), _createElementBlock("div", {
                        key: 3,
                        class: "m-assist-context q-mx-xs cursor-pointer",
                        id: "m-assist-context",
                        tabindex: "0",
                        role: "button",
                        "data-assist-context-level": _ctx.meter.level,
                        "data-percent": _ctx.meter.percent,
                        "aria-label": _ctx.meter.tooltip
                      }, [
                        _createVNode(_component_q_circular_progress, {
                          value: _ctx.meter.value,
                          size: "24px",
                          thickness: 0.2,
                          color: _ctx.meter.level === 'warning' ? 'warning' : 'primary',
                          "track-color": "grey-5",
                          "show-value": "",
                          "font-size": "8px"
                        }, {
                          default: _withCtx(() => [
                            _createTextVNode(_toDisplayString(_ctx.meter.percent), 1)
                          ]),
                          _: 1
                        }, 8, ["value", "color"]),
                        _createVNode(_component_q_tooltip, null, {
                          default: _withCtx(() => [
                            _createTextVNode(_toDisplayString(_ctx.meter.tooltip), 1)
                          ]),
                          _: 1
                        }),
                        _createVNode(_component_q_menu, {
                          anchor: "bottom right",
                          self: "top right"
                        }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_list, {
                              dense: "",
                              style: {"min-width":"220px"}
                            }, {
                              default: _withCtx(() => [
                                _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                  clickable: "",
                                  id: "m-assist-summarize",
                                  disable: _ctx.convo.summarizeNext,
                                  onClick: $event => (_ctx.summarize(true))
                                }, {
                                  default: _withCtx(() => [
                                    _createVNode(_component_q_item_section, null, {
                                      default: _withCtx(() => [
                                        _createTextVNode(_toDisplayString(_ctx.labels.summarizeEarlier), 1)
                                      ]),
                                      _: 1
                                    })
                                  ]),
                                  _: 1
                                }, 8, ["disable", "onClick"])), [
                                  [_directive_close_popup]
                                ])
                              ]),
                              _: 1
                            })
                          ]),
                          _: 1
                        })
                      ], 8, ["data-assist-context-level", "data-percent", "aria-label"]))
                    : _createCommentVNode("", true),
                  (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.pageActions, (action) => {
                    return (_openBlock(), _createBlock(_component_q_btn, {
                      key: action.source + (action.agent || action.screen),
                      flat: "",
                      round: "",
                      dense: "",
                      icon: action.icon || 'sym_o_bolt',
                      "aria-label": action.label,
                      "data-assist-page-action": action.agent || action.screen,
                      onClick: $event => (_ctx.runPageAction(action))
                    }, {
                      default: _withCtx(() => [
                        _createVNode(_component_q_tooltip, null, {
                          default: _withCtx(() => [
                            _createTextVNode(_toDisplayString(action.label), 1)
                          ]),
                          _: 2
                        }, 1024)
                      ]),
                      _: 2
                    }, 1032, ["icon", "aria-label", "data-assist-page-action", "onClick"]))
                  }), 128)),
                  _createVNode(_component_q_btn, {
                    flat: "",
                    round: "",
                    dense: "",
                    icon: "sym_o_edit_square",
                    id: "m-assist-new",
                    "aria-label": _ctx.labels.newConversation,
                    onClick: _ctx.newConversation
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_tooltip, null, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.labels.newConversation), 1)
                        ]),
                        _: 1
                      })
                    ]),
                    _: 1
                  }, 8, ["aria-label", "onClick"]),
                  _createVNode(_component_q_btn, {
                    flat: "",
                    round: "",
                    dense: "",
                    icon: "sym_o_history",
                    id: "m-assist-history",
                    class: _normalizeClass({'text-primary': _ctx.s.pane === 'history'}),
                    "aria-label": _ctx.labels.history,
                    onClick: $event => (_ctx.pane('history'))
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_tooltip, null, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.labels.history), 1)
                        ]),
                        _: 1
                      })
                    ]),
                    _: 1
                  }, 8, ["class", "aria-label", "onClick"]),
                  _createVNode(_component_q_btn, {
                    flat: "",
                    round: "",
                    dense: "",
                    icon: "sym_o_checklist",
                    id: "m-assist-tasks",
                    class: _normalizeClass({'text-primary': _ctx.s.pane === 'tasks'}),
                    "aria-label": _ctx.labels.tasks,
                    onClick: $event => (_ctx.pane('tasks'))
                  }, {
                    default: _withCtx(() => [
                      (_ctx.s.taskCount)
                        ? (_openBlock(), _createBlock(_component_q_badge, {
                            key: 0,
                            floating: "",
                            rounded: "",
                            color: "negative"
                          }, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.s.taskCount), 1)
                            ]),
                            _: 1
                          }))
                        : _createCommentVNode("", true),
                      _createVNode(_component_q_tooltip, null, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.labels.tasks), 1)
                        ]),
                        _: 1
                      })
                    ]),
                    _: 1
                  }, 8, ["class", "aria-label", "onClick"]),
                  _createVNode(_component_q_btn, {
                    flat: "",
                    round: "",
                    dense: "",
                    icon: "sym_o_more_vert",
                    id: "m-assist-menu",
                    "aria-label": _ctx.labels.menu
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_menu, {
                        anchor: "bottom right",
                        self: "top right"
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_list, {
                            dense: "",
                            style: {"min-width":"220px"}
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_item, {
                                tag: "label",
                                clickable: "",
                                id: "m-assist-follow-toggle"
                              }, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_item_section, null, {
                                    default: _withCtx(() => [
                                      _createTextVNode(_toDisplayString(_ctx.labels.followOn), 1)
                                    ]),
                                    _: 1
                                  }),
                                  _createVNode(_component_q_item_section, { side: "" }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_toggle, {
                                        dense: "",
                                        "model-value": _ctx.s.followOn,
                                        "onUpdate:modelValue": _ctx.toggleFollow
                                      }, null, 8, ["model-value", "onUpdate:modelValue"])
                                    ]),
                                    _: 1
                                  })
                                ]),
                                _: 1
                              }),
                              (_ctx.memoryOn)
                                ? (_openBlock(), _createBlock(_component_q_item, {
                                    key: 0,
                                    tag: "label",
                                    clickable: "",
                                    id: "m-assist-remember-toggle"
                                  }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_item_section, null, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(_ctx.labels.remember), 1)
                                        ]),
                                        _: 1
                                      }),
                                      _createVNode(_component_q_item_section, { side: "" }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_toggle, {
                                            dense: "",
                                            "model-value": _ctx.memoryGate.preference,
                                            "onUpdate:modelValue": _ctx.setRemember
                                          }, null, 8, ["model-value", "onUpdate:modelValue"])
                                        ]),
                                        _: 1
                                      })
                                    ]),
                                    _: 1
                                  }))
                                : _createCommentVNode("", true),
                              (_ctx.memoryOn)
                                ? _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                    key: 1,
                                    clickable: "",
                                    id: "m-assist-memory",
                                    active: _ctx.s.pane === 'memory',
                                    onClick: $event => (_ctx.pane('memory'))
                                  }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_item_section, null, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(_ctx.labels.memory), 1)
                                        ]),
                                        _: 1
                                      })
                                    ]),
                                    _: 1
                                  }, 8, ["active", "onClick"])), [
                                    [_directive_close_popup]
                                  ])
                                : _createCommentVNode("", true),
                              (_ctx.skillsOn)
                                ? _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                    key: 2,
                                    clickable: "",
                                    id: "m-assist-skills",
                                    active: _ctx.s.pane === 'skills',
                                    onClick: $event => (_ctx.pane('skills'))
                                  }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_item_section, null, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(_ctx.labels.mySkills), 1)
                                        ]),
                                        _: 1
                                      })
                                    ]),
                                    _: 1
                                  }, 8, ["active", "onClick"])), [
                                    [_directive_close_popup]
                                  ])
                                : _createCommentVNode("", true),
                              (_ctx.constitutionOn)
                                ? _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                    key: 3,
                                    clickable: "",
                                    id: "m-assist-constitution-item",
                                    active: _ctx.s.pane === 'constitution',
                                    onClick: $event => (_ctx.pane('constitution'))
                                  }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_item_section, null, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(_ctx.labels.constitution), 1)
                                        ]),
                                        _: 1
                                      })
                                    ]),
                                    _: 1
                                  }, 8, ["active", "onClick"])), [
                                    [_directive_close_popup]
                                  ])
                                : _createCommentVNode("", true),
                              (!_ctx.s.off.settings)
                                ? _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                    key: 4,
                                    clickable: "",
                                    id: "m-assist-settings-item",
                                    onClick: _ctx.openSettings
                                  }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_item_section, null, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(_ctx.labels.settings), 1)
                                        ]),
                                        _: 1
                                      })
                                    ]),
                                    _: 1
                                  }, 8, ["onClick"])), [
                                    [_directive_close_popup]
                                  ])
                                : _createCommentVNode("", true)
                            ]),
                            _: 1
                          })
                        ]),
                        _: 1
                      })
                    ]),
                    _: 1
                  }, 8, ["aria-label"]),
                  (_ctx.canFloat && !_ctx.floated)
                    ? (_openBlock(), _createBlock(_component_q_btn, {
                        key: 4,
                        flat: "",
                        round: "",
                        dense: "",
                        icon: "sym_o_picture_in_picture_alt",
                        id: "m-assist-undock",
                        "aria-label": _ctx.labels.undock,
                        onClick: _ctx.undock
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_tooltip, null, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.labels.undock), 1)
                            ]),
                            _: 1
                          })
                        ]),
                        _: 1
                      }, 8, ["aria-label", "onClick"]))
                    : _createCommentVNode("", true),
                  _createVNode(_component_q_btn, {
                    flat: "",
                    round: "",
                    dense: "",
                    icon: "sym_o_close",
                    id: "m-assist-close",
                    "aria-label": _ctx.labels.close,
                    onClick: _ctx.close
                  }, null, 8, ["aria-label", "onClick"])
                ]),
                (_ctx.convo.summarizeNext)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 1,
                      class: "row items-center no-wrap q-px-sm q-pb-xs text-caption m-assist-summarize-next",
                      id: "m-assist-summarize-next"
                    }, [
                      _createVNode(_component_q_icon, {
                        name: "sym_o_compress",
                        size: "xs",
                        class: "q-mr-xs"
                      }),
                      _createElementVNode("span", { class: "col" }, _toDisplayString(_ctx.labels.summarizeNext), 1),
                      _createVNode(_component_q_btn, {
                        flat: "",
                        dense: "",
                        "no-caps": "",
                        size: "sm",
                        color: "primary",
                        id: "m-assist-summarize-undo",
                        label: _ctx.labels.undo,
                        onClick: $event => (_ctx.summarize(false))
                      }, null, 8, ["label", "onClick"])
                    ]))
                  : _createCommentVNode("", true),
                (_ctx.phone && !_ctx.floated && _ctx.canvasView)
                  ? (_openBlock(), _createBlock(_component_q_btn_toggle, {
                      key: 2,
                      "model-value": 'chat',
                      dense: "",
                      unelevated: "",
                      "no-caps": "",
                      spread: "",
                      "toggle-color": "primary",
                      class: "q-mx-sm q-mb-xs",
                      "data-assist-canvas-tabs": "",
                      options: [{label: _ctx.labels.chat, value: 'chat', attrs: {'data-assist-tab': 'chat'}}, {label: _ctx.labels.canvas, value: 'canvas', attrs: {'data-assist-tab': 'canvas'}}],
                      "onUpdate:modelValue": (tab) => tab === 'canvas' && _ctx.canvasTab()
                    }, null, 8, ["options", "onUpdate:modelValue"]))
                  : _createCommentVNode("", true),
                (_ctx.canvasHidden)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 3,
                      class: "q-px-sm q-pb-xs"
                    }, [
                      _createVNode(_component_q_btn, {
                        flat: "",
                        dense: "",
                        "no-caps": "",
                        size: "sm",
                        color: "primary",
                        icon: "sym_o_dashboard",
                        id: "m-assist-show-canvas",
                        label: _ctx.labels.showCanvas + ': ' + _ctx.convo.canvas.title,
                        onClick: _ctx.showCanvas
                      }, null, 8, ["label", "onClick"])
                    ]))
                  : _createCommentVNode("", true),
                (_ctx.convo.status || _ctx.elsewhere || _ctx.convo.chips.length)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 4,
                      class: "q-px-sm q-pb-xs m-assist-subheader"
                    }, [
                      (_ctx.convo.status)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 0,
                            class: _normalizeClass(["row items-center no-wrap text-caption m-assist-status", {'cursor-pointer m-assist-status--go': _ctx.toApproval}]),
                            id: "m-assist-status",
                            role: _ctx.toApproval ? 'button' : undefined,
                            tabindex: _ctx.toApproval ? 0 : undefined,
                            onClick: _ctx.showApproval,
                            onKeydown: _withKeys(_withModifiers(_ctx.showApproval, ["prevent"]), ["enter"])
                          }, [
                            (!_ctx.paused)
                              ? (_openBlock(), _createBlock(_component_q_spinner_dots, {
                                  key: 0,
                                  size: "14px",
                                  class: "q-mr-xs"
                                }))
                              : (_openBlock(), _createBlock(_component_q_icon, {
                                  key: 1,
                                  name: "sym_o_pending_actions",
                                  color: "warning",
                                  size: "xs",
                                  class: "q-mr-xs"
                                })),
                            _createTextVNode(_toDisplayString(_ctx.convo.status), 1)
                          ], 42, ["role", "tabindex", "onClick", "onKeydown"]))
                        : _createCommentVNode("", true),
                      (_ctx.elsewhere)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 1,
                            class: "row items-center no-wrap text-caption",
                            id: "m-assist-elsewhere",
                            "data-assist-follow": "elsewhere"
                          }, [
                            _createTextVNode(_toDisplayString(_ctx.labels.followingElsewhere), 1),
                            _createVNode(_component_q_space),
                            _createVNode(_component_q_btn, {
                              flat: "",
                              dense: "",
                              "no-caps": "",
                              size: "sm",
                              color: "primary",
                              id: "m-assist-follow-here",
                              label: _ctx.labels.followHere,
                              onClick: _ctx.followHere
                            }, null, 8, ["label", "onClick"])
                          ]))
                        : _createCommentVNode("", true),
                      (_ctx.convo.chips.length)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 2,
                            class: "row q-gutter-xs",
                            id: "m-assist-chips"
                          }, [
                            (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.convo.chips, (chip) => {
                              return (_openBlock(), _createBlock(_component_q_chip, {
                                key: chip.key,
                                dense: "",
                                square: "",
                                size: "sm",
                                clickable: chip.kind === 'navigate',
                                "data-assist-chip": chip.kind,
                                onClick: $event => (_ctx.showChip(chip))
                              }, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(chip.kind === 'navigate' ? _ctx.labels.opened : _ctx.labels.filled) + " " + _toDisplayString(chip.label), 1),
                                  (chip.kind === 'navigate')
                                    ? (_openBlock(), _createElementBlock("span", {
                                        key: 0,
                                        class: "text-primary q-ml-xs"
                                      }, _toDisplayString(_ctx.labels.show), 1))
                                    : _createCommentVNode("", true)
                                ]),
                                _: 2
                              }, 1032, ["clickable", "data-assist-chip", "onClick"]))
                            }), 128))
                          ]))
                        : _createCommentVNode("", true)
                    ]))
                  : _createCommentVNode("", true),
                _createVNode(_component_q_separator),
                (_ctx.s.pane === 'history')
                  ? (_openBlock(), _createBlock(_component_m_assist_history, {
                      key: 5,
                      class: "col"
                    }))
                  : (_ctx.s.pane === 'tasks')
                    ? (_openBlock(), _createBlock(_component_m_assist_tasks, {
                        key: 6,
                        class: "col"
                      }))
                    : (_ctx.s.pane === 'memory')
                      ? (_openBlock(), _createBlock(_component_m_assist_memory, {
                          key: 7,
                          class: "col"
                        }))
                      : (_ctx.s.pane === 'skills')
                        ? (_openBlock(), _createBlock(_component_m_assist_skills, {
                            key: 8,
                            class: "col"
                          }))
                        : (_ctx.s.pane === 'skill' && _ctx.s.skillEditor)
                          ? (_openBlock(), _createBlock(_component_m_assist_skill_editor, {
                              key: 9,
                              class: "col"
                            }))
                          : (_ctx.s.pane === 'constitution' && _ctx.constitutionOn)
                            ? (_openBlock(), _createBlock(_component_m_assist_constitution, {
                                key: 10,
                                class: "col"
                              }))
                            : (_openBlock(), _createElementBlock(_Fragment, { key: 11 }, [
                                _createVNode(_component_m_assist_thread, {
                                  ref: "thread",
                                  class: "col"
                                }, null, 512),
                                (_ctx.handoffs.length || _ctx.approvals.length || _ctx.questions.length)
                                  ? (_openBlock(), _createElementBlock("div", {
                                      key: 0,
                                      class: "m-assist-cards q-px-sm q-pt-xs"
                                    }, [
                                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.handoffs, (card) => {
                                        return (_openBlock(), _createBlock(_component_m_assist_card, {
                                          key: 'h' + card.handoffId,
                                          kind: "handoff",
                                          card: card
                                        }, null, 8, ["card"]))
                                      }), 128)),
                                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.questions, (card) => {
                                        return (_openBlock(), _createBlock(_component_m_assist_card, {
                                          key: 'q' + card.questionId,
                                          kind: "question",
                                          card: card
                                        }, null, 8, ["card"]))
                                      }), 128))
                                    ]))
                                  : _createCommentVNode("", true),
                                _createVNode(_component_m_assist_composer)
                              ], 64)),
                (_ctx.constitutionDialog)
                  ? (_openBlock(), _createBlock(_component_m_reference_dialog, {
                      key: 12,
                      dialog: _ctx.constitutionDialog
                    }, null, 8, ["dialog"]))
                  : _createCommentVNode("", true),
                (_ctx.s.settings.open)
                  ? (_openBlock(), _createBlock(_component_m_assist_settings, { key: 13 }))
                  : _createCommentVNode("", true),
                _createElementVNode("div", {
                  class: "m-assist-announce",
                  "aria-live": "polite",
                  role: "status"
                }, _toDisplayString(_ctx.s.announce), 1)
              ], 42, ["onKeydown", "onKeyup"]))
            }
        } },
        "m-assist-button": { hash: "e021c73c", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, createVNode: _createVNode, normalizeClass: _normalizeClass } = Vue

            return function render(_ctx, _cache) {
              const _component_q_badge = _resolveComponent("q-badge")
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_btn = _resolveComponent("q-btn")

              return (_openBlock(), _createBlock(_component_q_btn, {
                flat: "",
                round: "",
                dense: "",
                id: "m-assist-button",
                icon: "sym_o_auto_awesome",
                class: _normalizeClass({'text-primary': _ctx.open}),
                "aria-label": _ctx.labels.assist,
                "aria-expanded": _ctx.open ? 'true' : 'false',
                onClick: _ctx.toggle
              }, {
                default: _withCtx(() => [
                  (_ctx.count)
                    ? (_openBlock(), _createBlock(_component_q_badge, {
                        key: 0,
                        floating: "",
                        rounded: "",
                        color: "negative",
                        "data-assist-badge": ""
                      }, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.count > 99 ? '99+' : _ctx.count), 1)
                        ]),
                        _: 1
                      }))
                    : (_ctx.listening)
                      ? (_openBlock(), _createBlock(_component_q_badge, {
                          key: 1,
                          floating: "",
                          rounded: "",
                          color: "positive",
                          "data-assist-listening": "",
                          "aria-label": _ctx.listenTitle
                        }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_icon, {
                              name: "sym_o_hearing",
                              size: "10px"
                            })
                          ]),
                          _: 1
                        }, 8, ["aria-label"]))
                      : _createCommentVNode("", true),
                  _createVNode(_component_q_tooltip, null, {
                    default: _withCtx(() => [
                      _createTextVNode(_toDisplayString(_ctx.labels.assist) + " (" + _toDisplayString(_ctx.$root.paletteKeyHint ? _ctx.$root.paletteKeyHint.replace('K', 'J') : 'Ctrl J') + ")", 1)
                    ]),
                    _: 1
                  })
                ]),
                _: 1
              }, 8, ["class", "aria-label", "aria-expanded", "onClick"]))
            }
        } },
        "m-assist-canvas": { hash: "958a1a6a", make: function (Vue) {
            const { resolveComponent: _resolveComponent, createVNode: _createVNode, toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, createTextVNode: _createTextVNode, withCtx: _withCtx, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, createElementBlock: _createElementBlock, resolveDynamicComponent: _resolveDynamicComponent, renderList: _renderList, Fragment: _Fragment, withModifiers: _withModifiers, withKeys: _withKeys } = Vue

            return function render(_ctx, _cache) {
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_badge = _resolveComponent("q-badge")
              const _component_q_spinner_dots = _resolveComponent("q-spinner-dots")
              const _component_q_space = _resolveComponent("q-space")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_input = _resolveComponent("q-input")

              return (_ctx.shown)
                ? (_openBlock(), _createElementBlock("div", {
                    key: 0,
                    class: "m-assist-canvas q-pa-md",
                    id: "m-assist-canvas",
                    "data-assist-canvas": "",
                    "data-version": _ctx.view.version,
                    "data-streaming": _ctx.view.streaming ? 'true' : undefined
                  }, [
                    _createElementVNode("div", { class: "row items-center no-wrap q-mb-sm m-assist-canvas-bar" }, [
                      _createVNode(_component_q_icon, {
                        name: "sym_o_dashboard",
                        size: "sm",
                        class: "q-mr-sm text-primary"
                      }),
                      _createElementVNode("div", {
                        class: "text-h6 ellipsis",
                        id: "m-assist-canvas-title"
                      }, _toDisplayString(_ctx.view.title || _ctx.labels.canvas), 1),
                      _createVNode(_component_q_badge, {
                        outline: "",
                        color: "primary",
                        class: "q-ml-sm"
                      }, {
                        default: _withCtx(() => [
                          _createTextVNode("v" + _toDisplayString(_ctx.view.version), 1)
                        ]),
                        _: 1
                      }),
                      (_ctx.view.streaming || _ctx.view.updating)
                        ? (_openBlock(), _createBlock(_component_q_spinner_dots, {
                            key: 0,
                            size: "18px",
                            class: "q-ml-sm",
                            "aria-label": _ctx.labels.canvasUpdating
                          }, null, 8, ["aria-label"]))
                        : _createCommentVNode("", true),
                      _createVNode(_component_q_space),
                      (_ctx.s.canvasPage)
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 1,
                            flat: "",
                            dense: "",
                            "no-caps": "",
                            icon: "sym_o_chat",
                            label: _ctx.labels.backToChat,
                            id: "m-assist-canvas-chat",
                            onClick: _ctx.backToChat
                          }, null, 8, ["label", "onClick"]))
                        : (_ctx.s.open && !_ctx.phone)
                          ? (_openBlock(), _createBlock(_component_q_btn, {
                              key: 2,
                              flat: "",
                              round: "",
                              dense: "",
                              icon: "sym_o_open_in_full",
                              id: "m-assist-canvas-page",
                              "aria-label": _ctx.labels.openInPage,
                              onClick: _ctx.inPage
                            }, {
                              default: _withCtx(() => [
                                _createVNode(_component_q_tooltip, null, {
                                  default: _withCtx(() => [
                                    _createTextVNode(_toDisplayString(_ctx.labels.openInPage), 1)
                                  ]),
                                  _: 1
                                })
                              ]),
                              _: 1
                            }, 8, ["aria-label", "onClick"]))
                          : _createCommentVNode("", true),
                      _createVNode(_component_q_btn, {
                        flat: "",
                        dense: "",
                        "no-caps": "",
                        icon: "sym_o_arrow_back",
                        label: _ctx.labels.backToPage,
                        id: "m-assist-canvas-back",
                        onClick: _ctx.back
                      }, null, 8, ["label", "onClick"]),
                      _createVNode(_component_q_btn, {
                        flat: "",
                        round: "",
                        dense: "",
                        icon: "sym_o_close",
                        id: "m-assist-canvas-close",
                        "aria-label": _ctx.labels.closeCanvas,
                        onClick: _ctx.close
                      }, null, 8, ["aria-label", "onClick"])
                    ]),
                    (!_ctx.s.canvasLoaded || !_ctx.dialect)
                      ? (_openBlock(), _createElementBlock("div", {
                          key: 0,
                          class: "q-pa-md m-muted"
                        }, _toDisplayString(_ctx.s.canvasError || _ctx.labels.loading), 1))
                      : (_openBlock(), _createBlock(_resolveDynamicComponent(_ctx.dialect), {
                          key: 1,
                          program: _ctx.view.program,
                          streaming: _ctx.view.streaming,
                          "artifact-id": _ctx.view.artifactId,
                          version: _ctx.view.version,
                          "initial-state": _ctx.view.state,
                          onProblems: _ctx.onProblems,
                          onState: _ctx.onState,
                          onAction: _ctx.onAction,
                          onNavigate: _ctx.onNavigate
                        }, null, 40, ["program", "streaming", "artifact-id", "version", "initial-state", "onProblems", "onState", "onAction", "onNavigate"])),
                    (_ctx.problems.length)
                      ? (_openBlock(), _createElementBlock("div", {
                          key: 2,
                          class: "q-mt-md m-assist-canvas-problems",
                          id: "m-assist-canvas-problems"
                        }, [
                          _createElementVNode("div", { class: "text-caption text-negative" }, _toDisplayString(_ctx.labels.canvasProblems), 1),
                          (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.problems, (problem, index) => {
                            return (_openBlock(), _createElementBlock("div", {
                              key: index,
                              class: "text-caption m-muted",
                              "data-assist-canvas-problem": ""
                            }, _toDisplayString(problem.problem) + " (" + _toDisplayString(problem.skill) + ")", 1))
                          }), 128))
                        ]))
                      : _createCommentVNode("", true),
                    _createElementVNode("div", { class: "row items-center no-wrap q-mt-md q-gutter-sm m-assist-canvas-adjust" }, [
                      _createVNode(_component_q_input, {
                        dense: "",
                        outlined: "",
                        modelValue: _ctx.adjust,
                        "onUpdate:modelValue": $event => ((_ctx.adjust) = $event),
                        placeholder: _ctx.labels.adjust,
                        class: "col",
                        for: "m-assist-canvas-adjust",
                        onKeydown: _withKeys(_withModifiers(_ctx.sendAdjust, ["prevent"]), ["enter"])
                      }, null, 8, ["modelValue", "onUpdate:modelValue", "placeholder", "onKeydown"]),
                      _createVNode(_component_q_btn, {
                        flat: "",
                        dense: "",
                        "no-caps": "",
                        color: "primary",
                        label: _ctx.labels.adjustSend,
                        id: "m-assist-canvas-adjust-send",
                        disable: !_ctx.adjust.trim(),
                        onClick: _ctx.sendAdjust
                      }, null, 8, ["label", "disable", "onClick"])
                    ])
                  ], 8, ["data-version", "data-streaming"]))
                : _createCommentVNode("", true)
            }
        } },
        "m-assist-card": { hash: "b0cc7b84", make: function (Vue) {
            const { resolveComponent: _resolveComponent, createVNode: _createVNode, toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, createTextVNode: _createTextVNode, withCtx: _withCtx, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, createElementBlock: _createElementBlock, normalizeClass: _normalizeClass, resolveDynamicComponent: _resolveDynamicComponent, renderList: _renderList, Fragment: _Fragment, withKeys: _withKeys } = Vue

            return function render(_ctx, _cache) {
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_space = _resolveComponent("q-space")
              const _component_q_badge = _resolveComponent("q-badge")
              const _component_q_chip = _resolveComponent("q-chip")
              const _component_q_input = _resolveComponent("q-input")
              const _component_q_card_section = _resolveComponent("q-card-section")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_card_actions = _resolveComponent("q-card-actions")
              const _component_q_select = _resolveComponent("q-select")
              const _component_q_checkbox = _resolveComponent("q-checkbox")
              const _component_q_card = _resolveComponent("q-card")

              return (_openBlock(), _createBlock(_component_q_card, {
                flat: "",
                bordered: "",
                class: "m-assist-card q-mb-sm",
                "data-assist-card": _ctx.kind,
                "data-status": _ctx.status,
                "data-approval-id": _ctx.card.approvalId,
                "data-question-id": _ctx.card.questionId,
                "data-handoff-id": _ctx.card.handoffId
              }, {
                default: _withCtx(() => [
                  (_ctx.kind === 'approval')
                    ? (_openBlock(), _createElementBlock(_Fragment, { key: 0 }, [
                        _createVNode(_component_q_card_section, { class: "q-pa-sm" }, {
                          default: _withCtx(() => [
                            _createElementVNode("div", { class: "row items-center no-wrap" }, [
                              _createVNode(_component_q_icon, {
                                name: _ctx.icon,
                                color: _ctx.card.classification === 'destructive' ? 'negative' : 'primary',
                                size: "xs",
                                class: "q-mr-xs"
                              }, null, 8, ["name", "color"]),
                              _createElementVNode("div", { class: "text-weight-medium ellipsis" }, _toDisplayString(_ctx.card.summary || _ctx.card.targetName), 1),
                              _createVNode(_component_q_space),
                              (!_ctx.pending)
                                ? (_openBlock(), _createBlock(_component_q_badge, {
                                    key: 0,
                                    outline: "",
                                    color: _ctx.badge.color,
                                    "data-assist-card-status": ""
                                  }, {
                                    default: _withCtx(() => [
                                      _createTextVNode(_toDisplayString(_ctx.badge.label), 1)
                                    ]),
                                    _: 1
                                  }, 8, ["color"]))
                                : _createCommentVNode("", true)
                            ]),
                            (_ctx.card.record && _ctx.card.record.label)
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 0,
                                  class: "q-mt-xs"
                                }, [
                                  _createVNode(_component_q_chip, {
                                    dense: "",
                                    square: "",
                                    size: "sm",
                                    icon: "sym_o_link"
                                  }, {
                                    default: _withCtx(() => [
                                      _createTextVNode(_toDisplayString(_ctx.card.record.label), 1)
                                    ]),
                                    _: 1
                                  })
                                ]))
                              : _createCommentVNode("", true),
                            (_ctx.card.risk && _ctx.card.risk.risk)
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 1,
                                  class: _normalizeClass(["text-caption q-mt-xs", _ctx.card.risk.risk === 'irreversible' ? 'text-negative' : 'm-muted']),
                                  "data-assist-risk": ""
                                }, _toDisplayString(_ctx.labels.risk) + ": " + _toDisplayString(_ctx.card.risk.risk) + " (" + _toDisplayString(_ctx.labels.riskFrom) + " " + _toDisplayString(_ctx.card.risk.skill) + ")", 3))
                              : _createCommentVNode("", true),
                            (_ctx.pending && _ctx.card.auto && _ctx.card.auto.reason)
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 2,
                                  class: "text-caption q-mt-xs",
                                  "data-assist-auto-reason": ""
                                }, _toDisplayString(_ctx.labels.autoAsks) + ": " + _toDisplayString(_ctx.card.auto.reason), 1))
                              : _createCommentVNode("", true),
                            (_ctx.renderer)
                              ? (_openBlock(), _createBlock(_resolveDynamicComponent(_ctx.renderer), {
                                  key: 3,
                                  card: _ctx.card,
                                  pending: _ctx.pending,
                                  class: "q-mt-xs",
                                  onArguments: $event => (_ctx.customArgs = $event)
                                }, null, 40, ["card", "pending", "onArguments"]))
                              : ((_ctx.card.changes || []).length && (_ctx.pending || _ctx.status === 'conflict'))
                                ? (_openBlock(), _createElementBlock("table", {
                                    key: 4,
                                    class: "m-assist-changes q-mt-xs"
                                  }, [
                                    _createElementVNode("tbody", null, [
                                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.card.changes, (change) => {
                                        return (_openBlock(), _createElementBlock("tr", {
                                          key: change.field,
                                          "data-field": change.field
                                        }, [
                                          _createElementVNode("td", { class: "text-weight-medium" }, _toDisplayString(change.label || change.field), 1),
                                          _createElementVNode("td", null, [
                                            _createElementVNode("span", { class: "m-assist-current" }, _toDisplayString(change.current === null || change.current === undefined || change.current === '' ? '—' : change.current), 1),
                                            _createTextVNode(" → "),
                                            _createElementVNode("span", { class: "m-assist-proposed" }, _toDisplayString(change.proposed), 1)
                                          ])
                                        ], 8, ["data-field"]))
                                      }), 128))
                                    ])
                                  ]))
                                : _createCommentVNode("", true),
                            (_ctx.status === 'conflict')
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 5,
                                  class: "text-caption text-negative q-mt-xs"
                                }, _toDisplayString(_ctx.card.targetName) + " " + _toDisplayString(_ctx.labels.conflict), 1))
                              : _createCommentVNode("", true),
                            (_ctx.previewRows.length)
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 6,
                                  class: "m-assist-preview text-caption q-mt-xs",
                                  "data-assist-preview": ""
                                }, [
                                  (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.previewRows, (row, index) => {
                                    return (_openBlock(), _createElementBlock("div", { key: index }, [
                                      _createTextVNode(_toDisplayString(row.action) + " " + _toDisplayString(row.entity) + " " + _toDisplayString(row.key) + ": ", 1),
                                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(row.fields || [], (field) => {
                                        return (_openBlock(), _createElementBlock("span", {
                                          key: field.field
                                        }, _toDisplayString(field.field) + " " + _toDisplayString(field.before) + " → " + _toDisplayString(field.after) + "; ", 1))
                                      }), 128))
                                    ]))
                                  }), 128))
                                ]))
                              : _createCommentVNode("", true),
                            (_ctx.card.preview && _ctx.card.preview.ok === false)
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 7,
                                  class: "text-caption text-negative q-mt-xs"
                                }, _toDisplayString(_ctx.card.preview.error || _ctx.card.preview.message), 1))
                              : _createCommentVNode("", true),
                            (_ctx.editing)
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 8,
                                  class: "q-mt-xs"
                                }, [
                                  _createVNode(_component_q_input, {
                                    modelValue: _ctx.argsText,
                                    "onUpdate:modelValue": $event => ((_ctx.argsText) = $event),
                                    type: "textarea",
                                    autogrow: "",
                                    dense: "",
                                    outlined: "",
                                    label: _ctx.labels.arguments,
                                    error: !!_ctx.argsError,
                                    "error-message": _ctx.argsError,
                                    "data-assist-args": ""
                                  }, null, 8, ["modelValue", "onUpdate:modelValue", "label", "error", "error-message"])
                                ]))
                              : _createCommentVNode("", true),
                            (_ctx.actionError)
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 9,
                                  class: "text-caption text-negative q-mt-xs",
                                  "data-assist-action-error": ""
                                }, _toDisplayString(_ctx.actionError), 1))
                              : _createCommentVNode("", true),
                            (_ctx.rejecting && _ctx.pending)
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 10,
                                  class: "q-mt-xs"
                                }, [
                                  _createVNode(_component_q_input, {
                                    modelValue: _ctx.feedback,
                                    "onUpdate:modelValue": $event => ((_ctx.feedback) = $event),
                                    type: "textarea",
                                    autogrow: "",
                                    dense: "",
                                    outlined: "",
                                    autofocus: "",
                                    label: _ctx.labels.feedback,
                                    "data-assist-feedback": "",
                                    onPaste: _ctx.onPaste,
                                    onDrop: _ctx.onPaste
                                  }, null, 8, ["modelValue", "onUpdate:modelValue", "label", "onPaste", "onDrop"]),
                                  ((_ctx.card.alternatives || []).length)
                                    ? (_openBlock(), _createElementBlock("div", {
                                        key: 0,
                                        class: "q-mt-xs"
                                      }, [
                                        (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.card.alternatives, (alt) => {
                                          return (_openBlock(), _createBlock(_component_q_chip, {
                                            key: alt,
                                            dense: "",
                                            clickable: "",
                                            size: "sm",
                                            onClick: $event => (_ctx.useAlternative(alt))
                                          }, {
                                            default: _withCtx(() => [
                                              _createTextVNode(_toDisplayString(alt), 1)
                                            ]),
                                            _: 2
                                          }, 1032, ["onClick"]))
                                        }), 128))
                                      ]))
                                    : _createCommentVNode("", true)
                                ]))
                              : _createCommentVNode("", true)
                          ]),
                          _: 1
                        }),
                        (_ctx.pending && !_ctx.own)
                          ? (_openBlock(), _createBlock(_component_q_card_actions, {
                              key: 0,
                              align: "left",
                              class: "q-pt-none q-px-sm q-pb-sm q-gutter-xs"
                            }, {
                              default: _withCtx(() => [
                                (!_ctx.rejecting)
                                  ? (_openBlock(), _createElementBlock(_Fragment, { key: 0 }, [
                                      _createVNode(_component_q_btn, {
                                        unelevated: "",
                                        "no-caps": "",
                                        dense: "",
                                        color: "primary",
                                        label: _ctx.approveLabel,
                                        loading: _ctx.busy || _ctx.acting,
                                        "data-assist-action": "approve",
                                        onClick: _ctx.approve
                                      }, null, 8, ["label", "loading", "onClick"]),
                                      (_ctx.card.canEdit)
                                        ? (_openBlock(), _createBlock(_component_q_btn, {
                                            key: 0,
                                            unelevated: "",
                                            "no-caps": "",
                                            dense: "",
                                            class: "m-btn-tonal",
                                            label: _ctx.editLabel,
                                            disable: _ctx.busy,
                                            "data-assist-action": "edit",
                                            onClick: _ctx.edit
                                          }, null, 8, ["label", "disable", "onClick"]))
                                        : _createCommentVNode("", true),
                                      (_ctx.editableArgs && !_ctx.editing)
                                        ? (_openBlock(), _createBlock(_component_q_btn, {
                                            key: 1,
                                            flat: "",
                                            "no-caps": "",
                                            dense: "",
                                            label: _ctx.labels.editArguments,
                                            "data-assist-action": "edit-arguments",
                                            onClick: _ctx.startEdit
                                          }, null, 8, ["label", "onClick"]))
                                        : _createCommentVNode("", true),
                                      _createVNode(_component_q_btn, {
                                        flat: "",
                                        "no-caps": "",
                                        dense: "",
                                        color: "negative",
                                        label: _ctx.labels.reject,
                                        disable: _ctx.busy,
                                        "data-assist-action": "reject",
                                        onClick: _ctx.startReject
                                      }, null, 8, ["label", "disable", "onClick"]),
                                      (_ctx.canPreview)
                                        ? (_openBlock(), _createBlock(_component_q_btn, {
                                            key: 2,
                                            flat: "",
                                            "no-caps": "",
                                            dense: "",
                                            icon: "sym_o_science",
                                            label: _ctx.labels.preview,
                                            loading: _ctx.previewing,
                                            "data-assist-action": "preview",
                                            onClick: _ctx.preview
                                          }, {
                                            default: _withCtx(() => [
                                              _createVNode(_component_q_tooltip, null, {
                                                default: _withCtx(() => [
                                                  _createTextVNode(_toDisplayString(_ctx.labels.previewNote), 1)
                                                ]),
                                                _: 1
                                              })
                                            ]),
                                            _: 1
                                          }, 8, ["label", "loading", "onClick"]))
                                        : _createCommentVNode("", true)
                                    ], 64))
                                  : (_openBlock(), _createBlock(_component_q_btn, {
                                      key: 1,
                                      unelevated: "",
                                      "no-caps": "",
                                      dense: "",
                                      color: "negative",
                                      label: _ctx.labels.rejectWith,
                                      loading: _ctx.busy,
                                      "data-assist-action": "reject-send",
                                      onClick: _ctx.reject
                                    }, null, 8, ["label", "loading", "onClick"]))
                              ]),
                              _: 1
                            }))
                          : (_ctx.status === 'conflict')
                            ? (_openBlock(), _createBlock(_component_q_card_actions, {
                                key: 1,
                                class: "q-pt-none q-px-sm q-pb-sm"
                              }, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_btn, {
                                    flat: "",
                                    "no-caps": "",
                                    dense: "",
                                    label: _ctx.labels.reviewAgain,
                                    "data-assist-action": "review",
                                    onClick: _ctx.review
                                  }, null, 8, ["label", "onClick"])
                                ]),
                                _: 1
                              }))
                            : _createCommentVNode("", true)
                      ], 64))
                    : (_ctx.kind === 'question')
                      ? (_openBlock(), _createElementBlock(_Fragment, { key: 1 }, [
                          _createVNode(_component_q_card_section, { class: "q-pa-sm" }, {
                            default: _withCtx(() => [
                              _createElementVNode("div", { class: "m-assist-pre" }, _toDisplayString(_ctx.card.text), 1),
                              (_ctx.options.length)
                                ? (_openBlock(), _createElementBlock("div", {
                                    key: 0,
                                    class: "q-mt-xs q-gutter-xs"
                                  }, [
                                    (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.options, (option) => {
                                      return (_openBlock(), _createBlock(_component_q_btn, {
                                        key: option.label,
                                        "no-caps": "",
                                        dense: "",
                                        unelevated: option.recommended || _ctx.picked.indexOf(option.label) >= 0,
                                        outline: !option.recommended && _ctx.picked.indexOf(option.label) < 0,
                                        color: "primary",
                                        label: option.label,
                                        disable: _ctx.busy,
                                        "data-assist-option": option.label,
                                        onClick: $event => (_ctx.choose(option))
                                      }, {
                                        default: _withCtx(() => [
                                          (option.recommended)
                                            ? (_openBlock(), _createBlock(_component_q_badge, {
                                                key: 0,
                                                floating: "",
                                                color: "positive",
                                                rounded: ""
                                              }, {
                                                default: _withCtx(() => [
                                                  _createTextVNode("★")
                                                ]),
                                                _: 1
                                              }))
                                            : _createCommentVNode("", true)
                                        ]),
                                        _: 2
                                      }, 1032, ["unelevated", "outline", "label", "disable", "data-assist-option", "onClick"]))
                                    }), 128))
                                  ]))
                                : _createCommentVNode("", true),
                              (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.fields, (field) => {
                                return (_openBlock(), _createElementBlock("div", {
                                  key: field.name,
                                  class: "q-mt-xs"
                                }, [
                                  (field.options && field.options.length)
                                    ? (_openBlock(), _createBlock(_component_q_select, {
                                        key: 0,
                                        modelValue: _ctx.values[field.name],
                                        "onUpdate:modelValue": $event => ((_ctx.values[field.name]) = $event),
                                        options: field.options,
                                        "emit-value": "",
                                        "map-options": "",
                                        dense: "",
                                        outlined: "",
                                        "stack-label": "",
                                        label: field.label + (field.required ? ' *' : ''),
                                        "data-assist-field": field.name
                                      }, null, 8, ["modelValue", "onUpdate:modelValue", "options", "label", "data-assist-field"]))
                                    : (field.type === 'boolean')
                                      ? (_openBlock(), _createBlock(_component_q_checkbox, {
                                          key: 1,
                                          modelValue: _ctx.values[field.name],
                                          "onUpdate:modelValue": $event => ((_ctx.values[field.name]) = $event),
                                          dense: "",
                                          label: field.label,
                                          "data-assist-field": field.name
                                        }, null, 8, ["modelValue", "onUpdate:modelValue", "label", "data-assist-field"]))
                                      : (_openBlock(), _createBlock(_component_q_input, {
                                          key: 2,
                                          modelValue: _ctx.values[field.name],
                                          "onUpdate:modelValue": $event => ((_ctx.values[field.name]) = $event),
                                          dense: "",
                                          outlined: "",
                                          "stack-label": "",
                                          type: field.type === 'number' ? 'number' : field.type === 'date' ? 'date' : 'text',
                                          label: field.label + (field.required ? ' *' : ''),
                                          "data-assist-field": field.name,
                                          onPaste: _ctx.onPaste,
                                          onDrop: _ctx.onPaste
                                        }, null, 8, ["modelValue", "onUpdate:modelValue", "type", "label", "data-assist-field", "onPaste", "onDrop"]))
                                ]))
                              }), 128)),
                              (_ctx.card.freeText !== false && !_ctx.budget)
                                ? (_openBlock(), _createBlock(_component_q_input, {
                                    key: 1,
                                    modelValue: _ctx.free,
                                    "onUpdate:modelValue": $event => ((_ctx.free) = $event),
                                    dense: "",
                                    outlined: "",
                                    class: "q-mt-xs",
                                    label: _ctx.options.length ? _ctx.labels.other : _ctx.labels.answer,
                                    "data-assist-free": "",
                                    onKeyup: _withKeys(_ctx.submitAnswer, ["enter"]),
                                    onPaste: _ctx.onPaste,
                                    onDrop: _ctx.onPaste
                                  }, null, 8, ["modelValue", "onUpdate:modelValue", "label", "onKeyup", "onPaste", "onDrop"]))
                                : _createCommentVNode("", true)
                            ]),
                            _: 1
                          }),
                          (!_ctx.budget && (_ctx.fields.length || _ctx.card.multi || _ctx.card.freeText !== false))
                            ? (_openBlock(), _createBlock(_component_q_card_actions, {
                                key: 0,
                                class: "q-pt-none q-px-sm q-pb-sm"
                              }, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_btn, {
                                    unelevated: "",
                                    "no-caps": "",
                                    dense: "",
                                    color: "primary",
                                    label: _ctx.labels.answer,
                                    loading: _ctx.busy,
                                    "data-assist-action": "answer",
                                    onClick: _ctx.submitAnswer
                                  }, null, 8, ["label", "loading", "onClick"])
                                ]),
                                _: 1
                              }))
                            : _createCommentVNode("", true)
                        ], 64))
                      : (_ctx.kind === 'handoff')
                        ? (_openBlock(), _createElementBlock(_Fragment, { key: 2 }, [
                            _createVNode(_component_q_card_section, {
                              class: "q-pa-sm",
                              id: "m-assist-handoff"
                            }, {
                              default: _withCtx(() => [
                                _createElementVNode("div", { class: "text-weight-medium" }, _toDisplayString(_ctx.card.lastOk === false || _ctx.status === 'failed' ? _ctx.labels.handoffFailed : _ctx.labels.handoff), 1),
                                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.handoffValues, (value) => {
                                  return (_openBlock(), _createElementBlock("div", {
                                    key: value.field,
                                    class: "text-caption"
                                  }, [
                                    _createTextVNode(_toDisplayString(value.label || value.field) + ": ", 1),
                                    _createElementVNode("span", { class: "m-assist-proposed" }, _toDisplayString(value.value), 1)
                                  ]))
                                }), 128))
                              ]),
                              _: 1
                            }),
                            (_ctx.confirmReturn)
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 0,
                                  class: "text-caption text-warning q-px-sm q-pb-xs",
                                  "data-assist-return-edited": ""
                                }, _toDisplayString(_ctx.labels.returnEdited), 1))
                              : _createCommentVNode("", true),
                            _createVNode(_component_q_card_actions, { class: "q-pt-none q-px-sm q-pb-sm" }, {
                              default: _withCtx(() => [
                                _createVNode(_component_q_btn, {
                                  flat: "",
                                  "no-caps": "",
                                  dense: "",
                                  color: "primary",
                                  label: _ctx.confirmReturn ? _ctx.labels.saveAnyway : _ctx.labels.letAssistSave,
                                  loading: _ctx.status === 'returning',
                                  disable: _ctx.status === 'abandoning',
                                  "data-assist-action": "return",
                                  onClick: _ctx.letAssistSave
                                }, null, 8, ["label", "loading", "disable", "onClick"]),
                                _createVNode(_component_q_btn, {
                                  flat: "",
                                  "no-caps": "",
                                  dense: "",
                                  label: _ctx.labels.skip,
                                  loading: _ctx.status === 'abandoning',
                                  disable: _ctx.status === 'returning',
                                  "data-assist-action": "skip",
                                  onClick: _ctx.skip
                                }, null, 8, ["label", "loading", "disable", "onClick"])
                              ]),
                              _: 1
                            })
                          ], 64))
                        : _createCommentVNode("", true)
                ]),
                _: 1
              }, 8, ["data-assist-card", "data-status", "data-approval-id", "data-question-id", "data-handoff-id"]))
            }
        } },
        "m-assist-change-set": { hash: "5ceac53", make: function (Vue) {
            const { renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, createBlock: _createBlock, createCommentVNode: _createCommentVNode, createVNode: _createVNode } = Vue

            return function render(_ctx, _cache) {
              const _component_q_input = _resolveComponent("q-input")
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_btn = _resolveComponent("q-btn")

              return (_openBlock(), _createElementBlock("div", {
                class: "m-assist-change-set",
                "data-assist-change-set": ""
              }, [
                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.rows, (row, index) => {
                  return (_openBlock(), _createElementBlock("div", {
                    key: index,
                    class: "text-caption",
                    "data-assist-change-row": ""
                  }, [
                    _createElementVNode("span", { class: "text-weight-medium" }, _toDisplayString(row.artifact), 1),
                    _createTextVNode(": " + _toDisplayString(row.change), 1)
                  ]))
                }), 128)),
                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.editable, (item, index) => {
                  return (_openBlock(), _createElementBlock("div", {
                    key: 'v' + index,
                    class: "q-mt-xs"
                  }, [
                    (_ctx.pending)
                      ? (_openBlock(), _createBlock(_component_q_input, {
                          key: 0,
                          dense: "",
                          outlined: "",
                          "stack-label": "",
                          label: item.label,
                          "model-value": _ctx.values[index] === undefined ? item.value : _ctx.values[index],
                          "onUpdate:modelValue": $event => (_ctx.changed(index, $event)),
                          "data-assist-change-value": index
                        }, null, 8, ["label", "model-value", "onUpdate:modelValue", "data-assist-change-value"]))
                      : _createCommentVNode("", true)
                  ]))
                }), 128)),
                _createElementVNode("div", { class: "q-mt-xs" }, [
                  (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.files, (file) => {
                    return (_openBlock(), _createElementBlock("div", {
                      key: file.file,
                      class: "text-caption m-muted",
                      "data-assist-change-file": ""
                    }, [
                      _createVNode(_component_q_icon, {
                        name: file.side === 'site' ? 'sym_o_extension' : 'sym_o_lock',
                        size: "xs"
                      }, null, 8, ["name"]),
                      _createTextVNode(" " + _toDisplayString(file.file.split('/').slice(-3).join('/')) + " ", 1),
                      _createElementVNode("span", { class: "text-positive" }, "+" + _toDisplayString(file.added), 1),
                      _createTextVNode(),
                      _createElementVNode("span", { class: "text-negative" }, "−" + _toDisplayString(file.removed), 1),
                      (file.new)
                        ? (_openBlock(), _createElementBlock("span", { key: 0 }, " (new)"))
                        : _createCommentVNode("", true),
                      (file.deleted)
                        ? (_openBlock(), _createElementBlock(_Fragment, { key: 1 }, [
                            _createTextVNode(" (" + _toDisplayString(_ctx.t("deleted")) + ")", 1),
                            (file.removedText)
                              ? (_openBlock(), _createElementBlock("details", {
                                  key: 0,
                                  "data-assist-change-removed": ""
                                }, [
                                  _createElementVNode("summary", null, _toDisplayString(_ctx.t("Its text")), 1),
                                  _createElementVNode("pre", {
                                    class: "text-negative",
                                    style: {"white-space":"pre-wrap"}
                                  }, _toDisplayString(file.removedText.replace(/^/gm, "−")), 1)
                                ]))
                              : _createCommentVNode("", true)
                          ], 64))
                        : _createCommentVNode("", true)
                    ]))
                  }), 128))
                ]),
                (_ctx.pending && _ctx.previewSrc)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 0,
                      class: "q-mt-xs"
                    }, [
                      _createVNode(_component_q_btn, {
                        flat: "",
                        "no-caps": "",
                        dense: "",
                        icon: "sym_o_visibility",
                        label: "Preview",
                        "data-assist-action": "preview-change-set",
                        onClick: $event => (_ctx.previewing = !_ctx.previewing)
                      }, null, 8, ["onClick"]),
                      (_ctx.previewing)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 0,
                            class: "q-mt-xs"
                          }, [
                            (_ctx.entityChange)
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 0,
                                  class: "text-caption m-muted"
                                }, _toDisplayString(_ctx.t("The new field's data appears after Accept, when its column is added.")), 1))
                              : _createCommentVNode("", true),
                            _createElementVNode("iframe", {
                              src: _ctx.previewSrc,
                              title: "Preview",
                              style: {"width":"100%","min-height":"24rem","border":"1px solid var(--m-border,rgba(0,0,0,.12))","border-radius":"4px"},
                              "data-assist-change-preview": ""
                            }, null, 8, ["src"])
                          ]))
                        : _createCommentVNode("", true)
                    ]))
                  : _createCommentVNode("", true)
              ]))
            }
        } },
        "m-assist-composer": { hash: "1558445b", make: function (Vue) {
            const { toDisplayString: _toDisplayString, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, resolveComponent: _resolveComponent, createVNode: _createVNode, renderList: _renderList, Fragment: _Fragment, createTextVNode: _createTextVNode, withCtx: _withCtx, createBlock: _createBlock, createElementVNode: _createElementVNode } = Vue

            return function render(_ctx, _cache) {
              const _component_m_assist_image_note = _resolveComponent("m-assist-image-note")
              const _component_q_chip = _resolveComponent("q-chip")
              const _component_q_spinner = _resolveComponent("q-spinner")
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_item_label = _resolveComponent("q-item-label")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_input = _resolveComponent("q-input")
              const _component_m_assist_mode = _resolveComponent("m-assist-mode")

              return (_openBlock(), _createElementBlock("div", {
                class: "m-assist-composer q-pa-sm",
                id: "m-assist-composer",
                onDragover: _ctx.onDragOver,
                onDrop: _ctx.onDrop,
                onPaste: _ctx.onPaste
              }, [
                (_ctx.s.error)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 0,
                      class: "text-caption text-negative q-mb-xs",
                      id: "m-assist-error"
                    }, _toDisplayString(_ctx.s.error), 1))
                  : _createCommentVNode("", true),
                _createVNode(_component_m_assist_image_note),
                (_ctx.prompts.length)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 1,
                      class: "row q-gutter-xs q-mb-xs m-assist-prompts",
                      id: "m-assist-prompts"
                    }, [
                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.prompts, (prompt, index) => {
                        return (_openBlock(), _createBlock(_component_q_chip, {
                          key: prompt.promptId || index,
                          clickable: "",
                          dense: "",
                          size: "sm",
                          icon: prompt.send ? 'sym_o_send' : undefined,
                          "data-assist-prompt": "",
                          "data-send": prompt.send ? 'true' : 'false',
                          onClick: $event => (_ctx.choosePrompt(prompt))
                        }, {
                          default: _withCtx(() => [
                            _createTextVNode(_toDisplayString(prompt.label || prompt.text), 1)
                          ]),
                          _: 2
                        }, 1032, ["icon", "data-send", "onClick"]))
                      }), 128))
                    ]))
                  : _createCommentVNode("", true),
                (_ctx.s.attachments.length)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 2,
                      class: "row q-gutter-xs q-mb-xs",
                      id: "m-assist-attachments"
                    }, [
                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.s.attachments, (file) => {
                        return (_openBlock(), _createBlock(_component_q_chip, {
                          key: file.key,
                          dense: "",
                          square: "",
                          removable: "",
                          size: "sm",
                          icon: file.status === 'failed' ? 'sym_o_error' : 'sym_o_attach_file',
                          color: file.status === 'failed' ? 'negative' : undefined,
                          "text-color": file.status === 'failed' ? 'white' : undefined,
                          title: file.error || file.mediaType,
                          "data-assist-attachment": file.status,
                          "remove-aria-label": _ctx.labels.remove,
                          onRemove: $event => (_ctx.removeFile(file))
                        }, {
                          default: _withCtx(() => [
                            (file.status === 'uploading')
                              ? (_openBlock(), _createBlock(_component_q_spinner, {
                                  key: 0,
                                  size: "12px",
                                  class: "q-mr-xs",
                                  "aria-label": _ctx.labels.uploading
                                }, null, 8, ["aria-label"]))
                              : _createCommentVNode("", true),
                            _createTextVNode(_toDisplayString(file.fileName || file.name), 1),
                            _createElementVNode("span", { class: "q-ml-xs m-muted" }, _toDisplayString(_ctx.sizeText(file.size)), 1)
                          ]),
                          _: 2
                        }, 1032, ["icon", "color", "text-color", "title", "data-assist-attachment", "remove-aria-label", "onRemove"]))
                      }), 128))
                    ]))
                  : _createCommentVNode("", true),
                (_ctx.s.webContext)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 3,
                      class: "row q-gutter-xs q-mb-xs",
                      id: "m-assist-web"
                    }, [
                      _createVNode(_component_q_chip, {
                        dense: "",
                        square: "",
                        removable: "",
                        size: "sm",
                        icon: "sym_o_public",
                        title: _ctx.s.webContext.url,
                        "remove-aria-label": _ctx.labels.remove,
                        onRemove: $event => (_ctx.s.webContext = null)
                      }, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.s.webContext.title || _ctx.s.webContext.url), 1)
                        ]),
                        _: 1
                      }, 8, ["title", "remove-aria-label", "onRemove"])
                    ]))
                  : _createCommentVNode("", true),
                (_ctx.commandHint)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 4,
                      class: "text-caption m-muted q-mb-xs"
                    }, _toDisplayString(_ctx.commandHint), 1))
                  : _createCommentVNode("", true),
                (_ctx.s.listen.on)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 5,
                      class: "text-caption text-positive q-mb-xs row items-center no-gutter",
                      id: "m-assist-listening",
                      role: "status",
                      "data-listen": _ctx.s.listen.state
                    }, [
                      _createVNode(_component_q_icon, {
                        name: "sym_o_graphic_eq",
                        class: "q-mr-xs"
                      }),
                      _createTextVNode(_toDisplayString(_ctx.listenText), 1)
                    ], 8, ["data-listen"]))
                  : _createCommentVNode("", true),
                (_ctx.mention && _ctx.mentionRows.length)
                  ? (_openBlock(), _createBlock(_component_q_list, {
                      key: 6,
                      dense: "",
                      bordered: "",
                      class: "m-assist-mentions q-mb-xs",
                      id: "m-assist-mentions"
                    }, {
                      default: _withCtx(() => [
                        (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.mentionRows, (row, index) => {
                          return (_openBlock(), _createBlock(_component_q_item, {
                            key: row.key || (row.recordEntity + row.recordId),
                            clickable: "",
                            dense: "",
                            active: index === _ctx.selected,
                            onClick: $event => (_ctx.pick(row))
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_item_section, null, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_item_label, { lines: "1" }, {
                                    default: _withCtx(() => [
                                      _createTextVNode(_toDisplayString(row.title), 1)
                                    ]),
                                    _: 2
                                  }, 1024),
                                  (row.subtitle)
                                    ? (_openBlock(), _createBlock(_component_q_item_label, {
                                        key: 0,
                                        caption: "",
                                        lines: "1"
                                      }, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(row.subtitle), 1)
                                        ]),
                                        _: 2
                                      }, 1024))
                                    : _createCommentVNode("", true)
                                ]),
                                _: 2
                              }, 1024)
                            ]),
                            _: 2
                          }, 1032, ["active", "onClick"]))
                        }), 128))
                      ]),
                      _: 1
                    }))
                  : _createCommentVNode("", true),
                _createElementVNode("div", { class: "row items-end no-wrap q-gutter-x-xs" }, [
                  (_ctx.attachOn)
                    ? (_openBlock(), _createElementBlock(_Fragment, { key: 0 }, [
                        _createVNode(_component_q_btn, {
                          flat: "",
                          round: "",
                          dense: "",
                          icon: "sym_o_attach_file",
                          id: "m-assist-attach",
                          "aria-label": _ctx.labels.attach,
                          onClick: _ctx.pickFiles
                        }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_tooltip, null, {
                              default: _withCtx(() => [
                                _createTextVNode(_toDisplayString(_ctx.labels.attach), 1)
                              ]),
                              _: 1
                            })
                          ]),
                          _: 1
                        }, 8, ["aria-label", "onClick"]),
                        _createElementVNode("input", {
                          ref: "files",
                          type: "file",
                          multiple: "",
                          accept: _ctx.accept,
                          id: "m-assist-file",
                          style: {"display":"none"},
                          onChange: _ctx.onFiles
                        }, null, 40, ["accept", "onChange"])
                      ], 64))
                    : _createCommentVNode("", true),
                  (_ctx.dictation)
                    ? (_openBlock(), _createBlock(_component_q_btn, {
                        key: 1,
                        flat: "",
                        round: "",
                        dense: "",
                        icon: _ctx.s.dictation.recording ? 'sym_o_stop_circle' : 'sym_o_mic',
                        color: _ctx.s.dictation.recording ? 'negative' : undefined,
                        loading: _ctx.s.dictation.busy,
                        id: "m-assist-dictate",
                        "data-assist-dictation": _ctx.dictation,
                        "data-recording": _ctx.s.dictation.recording ? 'true' : undefined,
                        "aria-label": _ctx.s.dictation.recording ? _ctx.labels.stopDictation : _ctx.labels.dictate,
                        onClick: _ctx.toggleDictation
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_tooltip, null, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.s.dictation.recording ? _ctx.labels.stopDictation : _ctx.labels.dictate), 1)
                            ]),
                            _: 1
                          })
                        ]),
                        _: 1
                      }, 8, ["icon", "color", "loading", "data-assist-dictation", "data-recording", "aria-label", "onClick"]))
                    : _createCommentVNode("", true),
                  (_ctx.listenOn)
                    ? (_openBlock(), _createBlock(_component_q_btn, {
                        key: 2,
                        flat: "",
                        round: "",
                        dense: "",
                        icon: _ctx.s.listen.on ? 'sym_o_hearing' : 'sym_o_hearing_disabled',
                        color: _ctx.s.listen.on ? 'positive' : undefined,
                        id: "m-assist-listen",
                        "data-listen": _ctx.s.listen.state,
                        "aria-pressed": _ctx.s.listen.on ? 'true' : 'false',
                        "aria-label": _ctx.s.listen.on ? _ctx.labels.stopListening : _ctx.listenLabel,
                        onClick: _ctx.toggleListening
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_tooltip, null, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.s.listen.on ? _ctx.labels.stopListening : _ctx.listenLabel), 1)
                            ]),
                            _: 1
                          })
                        ]),
                        _: 1
                      }, 8, ["icon", "color", "data-listen", "aria-pressed", "aria-label", "onClick"]))
                    : _createCommentVNode("", true),
                  _createVNode(_component_q_input, {
                    modelValue: _ctx.draft,
                    "onUpdate:modelValue": [$event => ((_ctx.draft) = $event), _ctx.onInput],
                    type: "textarea",
                    autogrow: "",
                    dense: "",
                    outlined: "",
                    class: "col m-assist-input",
                    "input-class": "m-assist-textarea",
                    placeholder: _ctx.labels.placeholder,
                    for: "m-assist-input",
                    name: "assistText",
                    onKeydown: _ctx.onKey
                  }, null, 8, ["modelValue", "onUpdate:modelValue", "placeholder", "onKeydown"]),
                  (_ctx.running)
                    ? (_openBlock(), _createBlock(_component_q_btn, {
                        key: 3,
                        unelevated: "",
                        round: "",
                        dense: "",
                        color: "negative",
                        icon: "sym_o_stop",
                        id: "m-assist-stop",
                        "aria-label": _ctx.labels.stop,
                        onClick: _ctx.stop
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_tooltip, null, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.labels.stop), 1)
                            ]),
                            _: 1
                          })
                        ]),
                        _: 1
                      }, 8, ["aria-label", "onClick"]))
                    : _createCommentVNode("", true),
                  _createVNode(_component_q_btn, {
                    unelevated: "",
                    round: "",
                    dense: "",
                    color: "primary",
                    icon: "sym_o_send",
                    id: "m-assist-send",
                    "aria-label": _ctx.labels.send,
                    disable: !_ctx.draft.trim() || _ctx.uploading,
                    onClick: _ctx.send
                  }, null, 8, ["aria-label", "disable", "onClick"])
                ]),
                (_ctx.modesOn)
                  ? (_openBlock(), _createBlock(_component_m_assist_mode, {
                      key: 7,
                      class: "q-mt-xs"
                    }))
                  : _createCommentVNode("", true)
              ], 40, ["onDragover", "onDrop", "onPaste"]))
            }
        } },
        "m-assist-history": { hash: "3d929818", make: function (Vue) {
            const { resolveComponent: _resolveComponent, createVNode: _createVNode, withCtx: _withCtx, renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, createBlock: _createBlock, createElementVNode: _createElementVNode, createCommentVNode: _createCommentVNode, withModifiers: _withModifiers, withKeys: _withKeys } = Vue

            return function render(_ctx, _cache) {
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_input = _resolveComponent("q-input")
              const _component_q_chip = _resolveComponent("q-chip")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_item_label = _resolveComponent("q-item-label")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_spinner = _resolveComponent("q-spinner")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_menu = _resolveComponent("q-menu")

              return (_openBlock(), _createElementBlock("div", {
                class: "m-assist-history column no-wrap",
                id: "m-assist-history-pane"
              }, [
                _createElementVNode("div", { class: "q-pa-sm" }, [
                  _createVNode(_component_q_input, {
                    modelValue: _ctx.history.search,
                    "onUpdate:modelValue": [$event => ((_ctx.history.search) = $event), _ctx.search],
                    dense: "",
                    outlined: "",
                    clearable: "",
                    placeholder: _ctx.labels.searchConversations
                  }, {
                    prepend: _withCtx(() => [
                      _createVNode(_component_q_icon, {
                        name: "sym_o_search",
                        size: "xs"
                      })
                    ]),
                    _: 1
                  }, 8, ["modelValue", "onUpdate:modelValue", "placeholder"]),
                  _createElementVNode("div", {
                    class: "row q-gutter-xs q-mt-xs",
                    "data-assist-history-filters": ""
                  }, [
                    (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.filters, (one) => {
                      return (_openBlock(), _createBlock(_component_q_chip, {
                        key: one.key,
                        dense: "",
                        clickable: "",
                        disable: one.disable,
                        outline: _ctx.history.filter !== one.key,
                        color: _ctx.history.filter === one.key ? 'primary' : null,
                        "text-color": _ctx.history.filter === one.key ? 'white' : null,
                        "data-assist-history-filter": one.key,
                        onClick: $event => (_ctx.setFilter(one.key))
                      }, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(one.label), 1)
                        ]),
                        _: 2
                      }, 1032, ["disable", "outline", "color", "text-color", "data-assist-history-filter", "onClick"]))
                    }), 128))
                  ])
                ]),
                _createVNode(_component_q_list, {
                  class: "col scroll",
                  separator: "",
                  dense: ""
                }, {
                  default: _withCtx(() => [
                    (!_ctx.history.loading && !_ctx.history.list.length)
                      ? (_openBlock(), _createBlock(_component_q_item, { key: 0 }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_item_section, { class: "m-muted" }, {
                              default: _withCtx(() => [
                                _createTextVNode(_toDisplayString(_ctx.labels.noConversations), 1)
                              ]),
                              _: 1
                            })
                          ]),
                          _: 1
                        }))
                      : _createCommentVNode("", true),
                    (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.history.list, (item) => {
                      return (_openBlock(), _createBlock(_component_q_item, {
                        key: item.conversationId,
                        clickable: "",
                        "data-conversation-id": item.conversationId,
                        onClick: $event => (_ctx.openOne(item))
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_item_section, null, {
                            default: _withCtx(() => [
                              (_ctx.history.editing && _ctx.history.editing.conversationId === item.conversationId)
                                ? (_openBlock(), _createBlock(_component_q_input, {
                                    key: 0,
                                    modelValue: _ctx.history.editing.title,
                                    "onUpdate:modelValue": $event => ((_ctx.history.editing.title) = $event),
                                    dense: "",
                                    autofocus: "",
                                    maxlength: "200",
                                    "aria-label": _ctx.labels.rename,
                                    "data-assist-history-rename": "",
                                    onClick: _withModifiers(() => {}, ["stop"]),
                                    onKeydown: [
                                      _withKeys(_withModifiers($event => (_ctx.endRename(item, true)), ["prevent"]), ["enter"]),
                                      _withKeys(_withModifiers($event => (_ctx.endRename(item, false)), ["prevent"]), ["esc"])
                                    ],
                                    onBlur: $event => (_ctx.endRename(item, true))
                                  }, null, 8, ["modelValue", "onUpdate:modelValue", "aria-label", "onClick", "onKeydown", "onBlur"]))
                                : (_openBlock(), _createBlock(_component_q_item_label, {
                                    key: 1,
                                    lines: "1"
                                  }, {
                                    default: _withCtx(() => [
                                      _createTextVNode(_toDisplayString(item.title || item.conversationId), 1)
                                    ]),
                                    _: 2
                                  }, 1024)),
                              _createVNode(_component_q_item_label, { caption: "" }, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.when(item.lastMessageDate || item.createdDate)) + _toDisplayString(item.statusId === 'AgcArchived' ? ' · ' + _ctx.labels.archived : ''), 1),
                                  (item.recordId)
                                    ? (_openBlock(), _createBlock(_component_q_icon, {
                                        key: 0,
                                        name: "sym_o_link",
                                        size: "xs",
                                        class: "q-ml-xs",
                                        "data-assist-history-record": item.recordId
                                      }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_tooltip, null, {
                                            default: _withCtx(() => [
                                              _createTextVNode(_toDisplayString(_ctx.labels.aboutRecord), 1)
                                            ]),
                                            _: 1
                                          })
                                        ]),
                                        _: 1
                                      }, 8, ["data-assist-history-record"]))
                                    : _createCommentVNode("", true)
                                ]),
                                _: 2
                              }, 1024)
                            ]),
                            _: 2
                          }, 1024),
                          _createVNode(_component_q_item_section, { side: "" }, {
                            default: _withCtx(() => [
                              (item.waiting)
                                ? (_openBlock(), _createBlock(_component_q_icon, {
                                    key: 0,
                                    name: "sym_o_pending_actions",
                                    color: "warning",
                                    size: "xs"
                                  }))
                                : (item.activeRunId)
                                  ? (_openBlock(), _createBlock(_component_q_spinner, {
                                      key: 1,
                                      size: "14px"
                                    }))
                                  : _createCommentVNode("", true)
                            ]),
                            _: 2
                          }, 1024),
                          _createVNode(_component_q_item_section, { side: "" }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_btn, {
                                dense: "",
                                flat: "",
                                round: "",
                                size: "xs",
                                icon: item.statusId === 'AgcArchived' ? 'sym_o_unarchive' : 'sym_o_archive',
                                "aria-label": item.statusId === 'AgcArchived' ? _ctx.labels.restore : _ctx.labels.archive,
                                "data-assist-archive": item.conversationId,
                                onClick: _withModifiers($event => (_ctx.archive(item, item.statusId !== 'AgcArchived')), ["stop"])
                              }, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_tooltip, null, {
                                    default: _withCtx(() => [
                                      _createTextVNode(_toDisplayString(item.statusId === 'AgcArchived' ? _ctx.labels.restore : _ctx.labels.archive), 1)
                                    ]),
                                    _: 2
                                  }, 1024)
                                ]),
                                _: 2
                              }, 1032, ["icon", "aria-label", "data-assist-archive", "onClick"])
                            ]),
                            _: 2
                          }, 1024),
                          _createVNode(_component_q_item_section, { side: "" }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_btn, {
                                dense: "",
                                flat: "",
                                round: "",
                                size: "xs",
                                icon: "sym_o_more_vert",
                                "aria-label": _ctx.labels.menu,
                                "data-assist-history-menu": item.conversationId,
                                onClick: _withModifiers(() => {}, ["stop"])
                              }, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_menu, { "auto-close": "" }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_list, {
                                        dense: "",
                                        style: {"min-width":"200px"}
                                      }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_item, {
                                            clickable: "",
                                            "data-assist-history-action": "rename",
                                            onClick: $event => (_ctx.startRename(item))
                                          }, {
                                            default: _withCtx(() => [
                                              _createVNode(_component_q_item_section, null, {
                                                default: _withCtx(() => [
                                                  _createTextVNode(_toDisplayString(_ctx.labels.rename), 1)
                                                ]),
                                                _: 1
                                              })
                                            ]),
                                            _: 1
                                          }, 8, ["onClick"]),
                                          _createVNode(_component_q_item, {
                                            clickable: "",
                                            disable: !_ctx.hasRecord && !_ctx.onRecord(item),
                                            "data-assist-history-action": "attach",
                                            onClick: $event => (_ctx.attach(item))
                                          }, {
                                            default: _withCtx(() => [
                                              _createVNode(_component_q_item_section, null, {
                                                default: _withCtx(() => [
                                                  _createTextVNode(_toDisplayString(_ctx.onRecord(item) ? _ctx.labels.detachRecord : _ctx.labels.attachRecord), 1)
                                                ]),
                                                _: 2
                                              }, 1024)
                                            ]),
                                            _: 2
                                          }, 1032, ["disable", "onClick"]),
                                          _createVNode(_component_q_item, {
                                            clickable: "",
                                            "data-assist-history-action": "export",
                                            onClick: $event => (_ctx.exportOne(item))
                                          }, {
                                            default: _withCtx(() => [
                                              _createVNode(_component_q_item_section, null, {
                                                default: _withCtx(() => [
                                                  _createTextVNode(_toDisplayString(_ctx.labels.exportMarkdown), 1)
                                                ]),
                                                _: 1
                                              })
                                            ]),
                                            _: 1
                                          }, 8, ["onClick"])
                                        ]),
                                        _: 2
                                      }, 1024)
                                    ]),
                                    _: 2
                                  }, 1024)
                                ]),
                                _: 2
                              }, 1032, ["aria-label", "data-assist-history-menu", "onClick"])
                            ]),
                            _: 2
                          }, 1024)
                        ]),
                        _: 2
                      }, 1032, ["data-conversation-id", "onClick"]))
                    }), 128)),
                    (_ctx.history.hasMore)
                      ? (_openBlock(), _createBlock(_component_q_item, { key: 1 }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_item_section, null, {
                              default: _withCtx(() => [
                                _createVNode(_component_q_btn, {
                                  flat: "",
                                  dense: "",
                                  "no-caps": "",
                                  label: _ctx.labels.showMore,
                                  loading: _ctx.history.loading,
                                  "data-assist-history-more": "",
                                  onClick: _ctx.more
                                }, null, 8, ["label", "loading", "onClick"])
                              ]),
                              _: 1
                            })
                          ]),
                          _: 1
                        }))
                      : _createCommentVNode("", true)
                  ]),
                  _: 1
                })
              ]))
            }
        } },
        "m-assist-markdown": { hash: "c4bef455", make: function (Vue) {
            const { toDisplayString: _toDisplayString, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode } = Vue

            return function render(_ctx, _cache) {
              return (_openBlock(), _createElementBlock("div", {
                class: "m-assist-markdown m-markdown",
                onClick: _ctx.onClick
              }, [
                (_ctx.failed)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 0,
                      class: "m-assist-pre"
                    }, _toDisplayString(_ctx.text), 1))
                  : (_openBlock(), _createElementBlock("div", {
                      key: 1,
                      class: "m-markdown-body",
                      innerHTML: _ctx.html
                    }, null, 8, ["innerHTML"]))
              ], 8, ["onClick"]))
            }
        } },
        "m-assist-memory": { hash: "fb3f308d", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, resolveComponent: _resolveComponent, createVNode: _createVNode, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, withModifiers: _withModifiers, withKeys: _withKeys, createTextVNode: _createTextVNode, withCtx: _withCtx, createBlock: _createBlock, renderList: _renderList, Fragment: _Fragment } = Vue

            return function render(_ctx, _cache) {
              const _component_q_toggle = _resolveComponent("q-toggle")
              const _component_q_checkbox = _resolveComponent("q-checkbox")
              const _component_q_input = _resolveComponent("q-input")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_space = _resolveComponent("q-space")
              const _component_q_item_label = _resolveComponent("q-item-label")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_list = _resolveComponent("q-list")

              return (_openBlock(), _createElementBlock("div", {
                class: "m-assist-memory scroll q-pa-sm",
                id: "m-assist-memory-pane"
              }, [
                _createElementVNode("div", { class: "text-subtitle2 q-mb-xs" }, _toDisplayString(_ctx.labels.memory), 1),
                _createElementVNode("div", null, [
                  _createVNode(_component_q_toggle, {
                    dense: "",
                    "model-value": _ctx.gate.effective,
                    label: _ctx.labels.remember,
                    disable: _ctx.busy,
                    id: "m-assist-memory-create",
                    "data-assist-memory": "create",
                    "onUpdate:modelValue": _ctx.setCreate
                  }, null, 8, ["model-value", "label", "disable", "onUpdate:modelValue"])
                ]),
                _createElementVNode("div", { class: "q-mt-xs" }, [
                  _createVNode(_component_q_checkbox, {
                    dense: "",
                    size: "sm",
                    "model-value": _ctx.onlyHere,
                    label: _ctx.labels.onlyConversation,
                    disable: _ctx.busy || !_ctx.conversationId,
                    id: "m-assist-memory-scope",
                    "data-assist-memory": "scope",
                    "onUpdate:modelValue": _ctx.setOnlyHere
                  }, null, 8, ["model-value", "label", "disable", "onUpdate:modelValue"])
                ]),
                _createElementVNode("div", { class: "text-caption m-muted q-my-xs" }, _toDisplayString(_ctx.labels.memoryNote), 1),
                (_ctx.pane.error)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 0,
                      class: "text-caption text-negative q-mb-xs m-assist-pre",
                      "data-assist-memory-error": ""
                    }, _toDisplayString(_ctx.pane.error), 1))
                  : _createCommentVNode("", true),
                _createElementVNode("div", { class: "row no-wrap items-start q-gutter-x-xs q-mb-sm" }, [
                  _createVNode(_component_q_input, {
                    modelValue: _ctx.adding,
                    "onUpdate:modelValue": $event => ((_ctx.adding) = $event),
                    dense: "",
                    outlined: "",
                    class: "col",
                    maxlength: "200",
                    placeholder: _ctx.labels.memoryText,
                    for: "m-assist-memory-add",
                    onKeydown: _withKeys(_withModifiers(_ctx.add, ["prevent"]), ["enter"])
                  }, null, 8, ["modelValue", "onUpdate:modelValue", "placeholder", "onKeydown"]),
                  _createVNode(_component_q_input, {
                    modelValue: _ctx.addDays,
                    "onUpdate:modelValue": $event => ((_ctx.addDays) = $event),
                    dense: "",
                    outlined: "",
                    type: "number",
                    min: "1",
                    class: "m-assist-days",
                    placeholder: _ctx.labels.memoryDays,
                    "aria-label": _ctx.labels.memoryDays
                  }, null, 8, ["modelValue", "onUpdate:modelValue", "placeholder", "aria-label"]),
                  _createVNode(_component_q_btn, {
                    unelevated: "",
                    dense: "",
                    "no-caps": "",
                    color: "primary",
                    label: _ctx.labels.addMemory,
                    disable: !_ctx.adding.trim() || _ctx.busy,
                    "data-assist-action": "memory-add",
                    onClick: _ctx.add
                  }, null, 8, ["label", "disable", "onClick"])
                ]),
                _createVNode(_component_q_list, {
                  dense: "",
                  separator: "",
                  bordered: "",
                  class: "q-mb-md"
                }, {
                  default: _withCtx(() => [
                    (!_ctx.pane.loading && !_ctx.pane.memories.length)
                      ? (_openBlock(), _createBlock(_component_q_item, { key: 0 }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_item_section, { class: "m-muted" }, {
                              default: _withCtx(() => [
                                _createTextVNode(_toDisplayString(_ctx.labels.noMemories), 1)
                              ]),
                              _: 1
                            })
                          ]),
                          _: 1
                        }))
                      : _createCommentVNode("", true),
                    (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.pane.memories, (memory) => {
                      return (_openBlock(), _createBlock(_component_q_item, {
                        key: memory.memoryId,
                        "data-assist-memory-id": memory.memoryId
                      }, {
                        default: _withCtx(() => [
                          (_ctx.editing === memory.memoryId)
                            ? (_openBlock(), _createBlock(_component_q_item_section, { key: 0 }, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_input, {
                                    modelValue: _ctx.editText,
                                    "onUpdate:modelValue": $event => ((_ctx.editText) = $event),
                                    dense: "",
                                    outlined: "",
                                    autogrow: "",
                                    maxlength: "200",
                                    "data-assist-memory-text": "",
                                    onKeydown: _withKeys(_withModifiers($event => (_ctx.saveEdit(memory)), ["prevent"]), ["enter"])
                                  }, null, 8, ["modelValue", "onUpdate:modelValue", "onKeydown"]),
                                  _createElementVNode("div", { class: "row no-wrap items-center q-gutter-xs q-mt-xs" }, [
                                    _createVNode(_component_q_input, {
                                      modelValue: _ctx.editDays,
                                      "onUpdate:modelValue": $event => ((_ctx.editDays) = $event),
                                      dense: "",
                                      outlined: "",
                                      type: "number",
                                      min: "1",
                                      class: "m-assist-days",
                                      placeholder: _ctx.labels.memoryDays,
                                      "aria-label": _ctx.labels.memoryDays
                                    }, null, 8, ["modelValue", "onUpdate:modelValue", "placeholder", "aria-label"]),
                                    _createVNode(_component_q_space),
                                    _createVNode(_component_q_btn, {
                                      flat: "",
                                      dense: "",
                                      "no-caps": "",
                                      label: _ctx.labels.cancel,
                                      onClick: $event => (_ctx.editing = null)
                                    }, null, 8, ["label", "onClick"]),
                                    _createVNode(_component_q_btn, {
                                      unelevated: "",
                                      dense: "",
                                      "no-caps": "",
                                      color: "primary",
                                      label: _ctx.labels.save,
                                      disable: !_ctx.editText.trim() || _ctx.busy,
                                      "data-assist-action": "memory-save",
                                      onClick: $event => (_ctx.saveEdit(memory))
                                    }, null, 8, ["label", "disable", "onClick"])
                                  ])
                                ]),
                                _: 2
                              }, 1024))
                            : (_openBlock(), _createElementBlock(_Fragment, { key: 1 }, [
                                _createVNode(_component_q_item_section, null, {
                                  default: _withCtx(() => [
                                    _createVNode(_component_q_item_label, { class: "m-assist-pre" }, {
                                      default: _withCtx(() => [
                                        _createTextVNode(_toDisplayString(memory.text), 1)
                                      ]),
                                      _: 2
                                    }, 1024),
                                    _createVNode(_component_q_item_label, { caption: "" }, {
                                      default: _withCtx(() => [
                                        _createTextVNode(_toDisplayString(_ctx.when(memory.createdDate)), 1),
                                        (memory.thruDate)
                                          ? (_openBlock(), _createElementBlock("span", { key: 0 }, " · " + _toDisplayString(_ctx.labels.until) + " " + _toDisplayString(_ctx.when(memory.thruDate)), 1))
                                          : _createCommentVNode("", true)
                                      ]),
                                      _: 2
                                    }, 1024)
                                  ]),
                                  _: 2
                                }, 1024),
                                _createVNode(_component_q_item_section, { side: "" }, {
                                  default: _withCtx(() => [
                                    _createElementVNode("div", { class: "row no-wrap" }, [
                                      _createVNode(_component_q_btn, {
                                        flat: "",
                                        round: "",
                                        dense: "",
                                        size: "sm",
                                        icon: "sym_o_edit",
                                        "aria-label": _ctx.labels.edit,
                                        "data-assist-action": "memory-edit",
                                        onClick: $event => (_ctx.startEdit(memory))
                                      }, null, 8, ["aria-label", "onClick"]),
                                      _createVNode(_component_q_btn, {
                                        flat: "",
                                        round: "",
                                        dense: "",
                                        size: "sm",
                                        icon: "sym_o_delete",
                                        "aria-label": _ctx.labels.forget,
                                        disable: _ctx.busy,
                                        "data-assist-action": "memory-forget",
                                        onClick: $event => (_ctx.forget(memory))
                                      }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_tooltip, null, {
                                            default: _withCtx(() => [
                                              _createTextVNode(_toDisplayString(_ctx.labels.forget), 1)
                                            ]),
                                            _: 1
                                          })
                                        ]),
                                        _: 1
                                      }, 8, ["aria-label", "disable", "onClick"])
                                    ])
                                  ]),
                                  _: 2
                                }, 1024)
                              ], 64))
                        ]),
                        _: 2
                      }, 1032, ["data-assist-memory-id"]))
                    }), 128))
                  ]),
                  _: 1
                }),
                _createElementVNode("div", { class: "text-subtitle2 q-mb-xs" }, _toDisplayString(_ctx.labels.lessons), 1),
                _createVNode(_component_q_list, {
                  dense: "",
                  separator: "",
                  bordered: ""
                }, {
                  default: _withCtx(() => [
                    (!_ctx.pane.loading && !_ctx.pane.lessons.length)
                      ? (_openBlock(), _createBlock(_component_q_item, { key: 0 }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_item_section, { class: "m-muted" }, {
                              default: _withCtx(() => [
                                _createTextVNode(_toDisplayString(_ctx.labels.noLessons), 1)
                              ]),
                              _: 1
                            })
                          ]),
                          _: 1
                        }))
                      : _createCommentVNode("", true),
                    (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.pane.lessons, (lesson) => {
                      return (_openBlock(), _createBlock(_component_q_item, {
                        key: lesson.lessonId,
                        "data-assist-lesson-id": lesson.lessonId,
                        "data-status": lesson.status
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_item_section, null, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_item_label, { class: "m-assist-pre" }, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(lesson.text), 1)
                                ]),
                                _: 2
                              }, 1024),
                              _createVNode(_component_q_item_label, { caption: "" }, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(lesson.anchor) + " · " + _toDisplayString(lesson.status), 1)
                                ]),
                                _: 2
                              }, 1024)
                            ]),
                            _: 2
                          }, 1024),
                          (lesson.status === 'proposed')
                            ? (_openBlock(), _createBlock(_component_q_item_section, {
                                key: 0,
                                side: ""
                              }, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_btn, {
                                    flat: "",
                                    dense: "",
                                    "no-caps": "",
                                    size: "sm",
                                    color: "negative",
                                    label: _ctx.labels.deleteLesson,
                                    disable: _ctx.busy,
                                    "data-assist-action": "lesson-delete",
                                    onClick: $event => (_ctx.deleteLesson(lesson))
                                  }, null, 8, ["label", "disable", "onClick"])
                                ]),
                                _: 2
                              }, 1024))
                            : _createCommentVNode("", true)
                        ]),
                        _: 2
                      }, 1032, ["data-assist-lesson-id", "data-status"]))
                    }), 128))
                  ]),
                  _: 1
                })
              ]))
            }
        } },
        "m-assist-mode": { hash: "94685d67", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, createVNode: _createVNode, renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, normalizeClass: _normalizeClass, createBlock: _createBlock, createCommentVNode: _createCommentVNode, resolveDirective: _resolveDirective, withDirectives: _withDirectives, createElementVNode: _createElementVNode } = Vue

            return function render(_ctx, _cache) {
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item_label = _resolveComponent("q-item-label")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_menu = _resolveComponent("q-menu")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_openBlock(), _createElementBlock("div", {
                class: "m-assist-mode-line row items-center",
                id: "m-assist-mode",
                "data-mode": _ctx.mode
              }, [
                _createElementVNode("span", {
                  class: _normalizeClass(["m-assist-mode", 'm-assist-mode--' + _ctx.mode])
                }, [
                  _createVNode(_component_q_btn, {
                    flat: "",
                    dense: "",
                    "no-caps": "",
                    icon: _ctx.icon,
                    label: _ctx.label,
                    "aria-keyshortcuts": "Shift+Tab",
                    "aria-label": _ctx.labels.mode + ': ' + _ctx.label + '. ' + _ctx.tip,
                    "data-assist-action": "mode-next",
                    onClick: _ctx.next
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_tooltip, null, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.tip), 1)
                        ]),
                        _: 1
                      })
                    ]),
                    _: 1
                  }, 8, ["icon", "label", "aria-label", "onClick"]),
                  _createVNode(_component_q_btn, {
                    flat: "",
                    dense: "",
                    icon: "sym_o_arrow_drop_up",
                    "aria-label": _ctx.labels.modeChoose,
                    "aria-haspopup": "menu",
                    "data-assist-action": "mode-menu"
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_menu, {
                        anchor: "top left",
                        self: "bottom left",
                        "max-width": "300px"
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_list, {
                            dense: "",
                            role: "menu"
                          }, {
                            default: _withCtx(() => [
                              (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.options, (option) => {
                                return _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                  key: option.name,
                                  clickable: "",
                                  role: "menuitemradio",
                                  "aria-checked": option.name === _ctx.mode ? 'true' : 'false',
                                  active: option.name === _ctx.mode,
                                  "active-class": "m-assist-mode-active",
                                  "data-assist-mode": option.name,
                                  onClick: $event => (_ctx.choose(option.name))
                                }, {
                                  default: _withCtx(() => [
                                    _createVNode(_component_q_item_section, { side: "" }, {
                                      default: _withCtx(() => [
                                        _createVNode(_component_q_icon, {
                                          name: option.icon,
                                          size: "xs",
                                          class: _normalizeClass('m-assist-mode--' + option.name)
                                        }, null, 8, ["name", "class"])
                                      ]),
                                      _: 2
                                    }, 1024),
                                    _createVNode(_component_q_item_section, null, {
                                      default: _withCtx(() => [
                                        _createVNode(_component_q_item_label, null, {
                                          default: _withCtx(() => [
                                            _createTextVNode(_toDisplayString(option.label), 1)
                                          ]),
                                          _: 2
                                        }, 1024),
                                        _createVNode(_component_q_item_label, { caption: "" }, {
                                          default: _withCtx(() => [
                                            _createTextVNode(_toDisplayString(option.note), 1)
                                          ]),
                                          _: 2
                                        }, 1024),
                                        (option.name === 'auto' && _ctx.judge)
                                          ? (_openBlock(), _createBlock(_component_q_item_label, {
                                              key: 0,
                                              caption: "",
                                              lines: "2",
                                              title: _ctx.judge.text,
                                              "data-assist-judge": _ctx.judge.state
                                            }, {
                                              default: _withCtx(() => [
                                                _createVNode(_component_q_icon, {
                                                  name: _ctx.judgeIcon,
                                                  size: "xs"
                                                }, null, 8, ["name"]),
                                                _createTextVNode(" " + _toDisplayString(_ctx.judge.name ? _ctx.judge.name + ': ' : '') + _toDisplayString(_ctx.judge.short), 1)
                                              ]),
                                              _: 1
                                            }, 8, ["title", "data-assist-judge"]))
                                          : _createCommentVNode("", true)
                                      ]),
                                      _: 2
                                    }, 1024),
                                    _createVNode(_component_q_item_section, { side: "" }, {
                                      default: _withCtx(() => [
                                        (option.name === _ctx.mode)
                                          ? (_openBlock(), _createBlock(_component_q_icon, {
                                              key: 0,
                                              name: "sym_o_check",
                                              size: "xs"
                                            }))
                                          : _createCommentVNode("", true)
                                      ]),
                                      _: 2
                                    }, 1024)
                                  ]),
                                  _: 2
                                }, 1032, ["aria-checked", "active", "data-assist-mode", "onClick"])), [
                                  [_directive_close_popup]
                                ])
                              }), 128))
                            ]),
                            _: 1
                          })
                        ]),
                        _: 1
                      })
                    ]),
                    _: 1
                  }, 8, ["aria-label"])
                ], 2),
                (_ctx.waits)
                  ? (_openBlock(), _createElementBlock("span", {
                      key: 0,
                      class: "text-caption m-muted q-ml-sm",
                      "data-assist-mode-waits": ""
                    }, _toDisplayString(_ctx.labels.modeNextStep), 1))
                  : _createCommentVNode("", true),
                (_ctx.progress)
                  ? (_openBlock(), _createBlock(_component_q_btn, {
                      key: 1,
                      flat: "",
                      dense: "",
                      "no-caps": "",
                      icon: "sym_o_checklist",
                      class: "q-ml-sm",
                      label: _ctx.progressText,
                      "data-assist-action": "plan-progress",
                      onClick: _ctx.showPlan
                    }, null, 8, ["label", "onClick"]))
                  : _createCommentVNode("", true)
              ], 8, ["data-mode"]))
            }
        } },
        "m-assist-plan": { hash: "e4d592bc", make: function (Vue) {
            const { toDisplayString: _toDisplayString, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, resolveComponent: _resolveComponent, createBlock: _createBlock, renderList: _renderList, Fragment: _Fragment, normalizeClass: _normalizeClass, createElementVNode: _createElementVNode, createVNode: _createVNode, createTextVNode: _createTextVNode, withCtx: _withCtx } = Vue

            return function render(_ctx, _cache) {
              const _component_m_assist_markdown = _resolveComponent("m-assist-markdown")
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_input = _resolveComponent("q-input")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_m_assist_plan_file = _resolveComponent("m-assist-plan-file")

              return (_openBlock(), _createElementBlock("div", {
                class: "m-assist-plan",
                tabindex: "-1",
                "data-assist-plan": "",
                "data-state": _ctx.state
              }, [
                (_ctx.state === 'expired')
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 0,
                      class: "text-caption q-mb-xs"
                    }, _toDisplayString(_ctx.labels.planExpiredNote), 1))
                  : _createCommentVNode("", true),
                (_ctx.plan)
                  ? (_openBlock(), _createElementBlock(_Fragment, { key: 1 }, [
                      (_ctx.summary)
                        ? (_openBlock(), _createBlock(_component_m_assist_markdown, {
                            key: 0,
                            text: _ctx.summary,
                            class: "q-mb-xs",
                            "data-assist-plan-summary": ""
                          }, null, 8, ["text"]))
                        : _createCommentVNode("", true),
                      (_ctx.list.length)
                        ? (_openBlock(), _createElementBlock("ol", {
                            key: 1,
                            class: "m-assist-plan-steps",
                            "data-assist-plan-steps": ""
                          }, [
                            (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.list, (step, at) => {
                              return (_openBlock(), _createElementBlock("li", {
                                key: at,
                                "data-done": _ctx.tracked ? (step.done ? 'true' : 'false') : undefined
                              }, [
                                (_ctx.tracked)
                                  ? (_openBlock(), _createBlock(_component_q_icon, {
                                      key: 0,
                                      name: step.done ? 'sym_o_check_circle' : 'sym_o_radio_button_unchecked',
                                      size: "xs",
                                      class: _normalizeClass(step.done ? 'm-assist-plan-done' : 'm-muted'),
                                      "aria-label": step.done ? _ctx.labels.planStepDone : _ctx.labels.planStepOpen,
                                      role: "img"
                                    }, null, 8, ["name", "class", "aria-label"]))
                                  : (_openBlock(), _createElementBlock("span", {
                                      key: 1,
                                      "aria-hidden": "true"
                                    }, _toDisplayString(at + 1) + ".", 1)),
                                _createElementVNode("span", null, _toDisplayString(_ctx.plain(step.text)), 1)
                              ], 8, ["data-done"]))
                            }), 128))
                          ]))
                        : _createCommentVNode("", true),
                      (_ctx.textShown)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 2,
                            class: _normalizeClass(["m-assist-plan-text", {'m-assist-plan-text--all': _ctx.all || !_ctx.long}]),
                            tabindex: "0",
                            role: "region",
                            "aria-label": _ctx.plan.title,
                            "data-assist-plan-text": ""
                          }, [
                            _createVNode(_component_m_assist_markdown, { text: _ctx.body }, null, 8, ["text"])
                          ], 10, ["aria-label"]))
                        : _createCommentVNode("", true),
                      (_ctx.editing)
                        ? (_openBlock(), _createElementBlock(_Fragment, { key: 3 }, [
                            _createVNode(_component_q_input, {
                              modelValue: _ctx.text,
                              "onUpdate:modelValue": $event => ((_ctx.text) = $event),
                              type: "textarea",
                              autogrow: "",
                              dense: "",
                              outlined: "",
                              "stack-label": "",
                              label: _ctx.labels.planText,
                              "input-class": "m-assist-plan-edit",
                              class: "q-mt-sm",
                              "data-assist-plan-edit": "text"
                            }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                            _createVNode(_component_q_input, {
                              modelValue: _ctx.steps,
                              "onUpdate:modelValue": $event => ((_ctx.steps) = $event),
                              type: "textarea",
                              autogrow: "",
                              dense: "",
                              outlined: "",
                              "stack-label": "",
                              label: _ctx.labels.planSteps,
                              class: "q-mt-sm",
                              "data-assist-plan-edit": "steps"
                            }, null, 8, ["modelValue", "onUpdate:modelValue", "label"])
                          ], 64))
                        : _createCommentVNode("", true),
                      _createElementVNode("div", { class: "row items-center q-gutter-x-xs" }, [
                        (_ctx.textShown && _ctx.long)
                          ? (_openBlock(), _createBlock(_component_q_btn, {
                              key: 0,
                              flat: "",
                              dense: "",
                              "no-caps": "",
                              size: "sm",
                              icon: _ctx.all ? 'sym_o_unfold_less' : 'sym_o_unfold_more',
                              label: _ctx.all ? _ctx.labels.planShowLess : _ctx.labels.planShowAll,
                              "data-assist-action": "plan-all",
                              onClick: $event => (_ctx.all = !_ctx.all)
                            }, null, 8, ["icon", "label", "onClick"]))
                          : _createCommentVNode("", true),
                        (!_ctx.pending && _ctx.body)
                          ? (_openBlock(), _createBlock(_component_q_btn, {
                              key: 1,
                              flat: "",
                              dense: "",
                              "no-caps": "",
                              size: "sm",
                              icon: _ctx.textShown ? 'sym_o_expand_less' : 'sym_o_expand_more',
                              label: _ctx.textShown ? _ctx.labels.planHide : _ctx.labels.planShow,
                              "aria-expanded": _ctx.textShown ? 'true' : 'false',
                              "data-assist-action": "plan-show",
                              onClick: $event => (_ctx.open = !_ctx.textShown)
                            }, null, 8, ["icon", "label", "aria-expanded", "onClick"]))
                          : _createCommentVNode("", true),
                        (!_ctx.editing)
                          ? (_openBlock(), _createElementBlock(_Fragment, { key: 2 }, [
                              _createVNode(_component_q_btn, {
                                flat: "",
                                round: "",
                                dense: "",
                                size: "sm",
                                icon: "sym_o_content_copy",
                                "aria-label": _ctx.labels.copy,
                                "data-assist-action": "plan-copy",
                                onClick: _ctx.copy
                              }, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_tooltip, null, {
                                    default: _withCtx(() => [
                                      _createTextVNode(_toDisplayString(_ctx.labels.copy), 1)
                                    ]),
                                    _: 1
                                  })
                                ]),
                                _: 1
                              }, 8, ["aria-label", "onClick"]),
                              (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.actions, (action) => {
                                return (_openBlock(), _createBlock(_component_q_btn, {
                                  key: action.key,
                                  flat: "",
                                  round: "",
                                  dense: "",
                                  size: "sm",
                                  icon: action.icon || 'sym_o_bolt',
                                  "aria-label": action.label,
                                  "data-assist-response-action": action.key,
                                  onClick: $event => (_ctx.keep(action))
                                }, {
                                  default: _withCtx(() => [
                                    _createVNode(_component_q_tooltip, null, {
                                      default: _withCtx(() => [
                                        _createTextVNode(_toDisplayString(action.label), 1)
                                      ]),
                                      _: 2
                                    }, 1024)
                                  ]),
                                  _: 2
                                }, 1032, ["icon", "aria-label", "data-assist-response-action", "onClick"]))
                              }), 128))
                            ], 64))
                          : _createCommentVNode("", true)
                      ]),
                      (_ctx.plan.file)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 4,
                            class: "text-caption"
                          }, [
                            _createVNode(_component_m_assist_plan_file, {
                              file: _ctx.plan.file
                            }, null, 8, ["file"])
                          ]))
                        : _createCommentVNode("", true),
                      (_ctx.pending)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 5,
                            class: "text-caption m-muted q-mt-xs",
                            "data-assist-plan-tried": ""
                          }, [
                            (_ctx.tried.length)
                              ? (_openBlock(), _createElementBlock(_Fragment, { key: 0 }, [
                                  _createTextVNode(_toDisplayString(_ctx.labels.planTried) + ":", 1),
                                  (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.tried, (one) => {
                                    return (_openBlock(), _createElementBlock("div", {
                                      key: one.key,
                                      class: "m-assist-plan-try"
                                    }, [
                                      _createVNode(_component_q_icon, {
                                        name: one.failed ? 'sym_o_error' : 'sym_o_science',
                                        size: "xs",
                                        color: one.failed ? 'negative' : undefined
                                      }, null, 8, ["name", "color"]),
                                      _createTextVNode(" " + _toDisplayString(one.text), 1),
                                      (one.brief)
                                        ? (_openBlock(), _createElementBlock(_Fragment, { key: 0 }, [
                                            _createTextVNode(" (" + _toDisplayString(one.brief) + ")", 1)
                                          ], 64))
                                        : _createCommentVNode("", true)
                                    ]))
                                  }), 128))
                                ], 64))
                              : (_openBlock(), _createElementBlock(_Fragment, { key: 1 }, [
                                  _createTextVNode(_toDisplayString(_ctx.labels.planNotTried), 1)
                                ], 64))
                          ]))
                        : _createCommentVNode("", true)
                    ], 64))
                  : _createCommentVNode("", true),
                (_ctx.error)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 2,
                      class: "text-caption text-negative q-mt-xs",
                      role: "alert",
                      "data-assist-plan-error": ""
                    }, _toDisplayString(_ctx.error), 1))
                  : _createCommentVNode("", true),
                (_ctx.waits)
                  ? (_openBlock(), _createElementBlock(_Fragment, { key: 3 }, [
                      (_ctx.asking)
                        ? (_openBlock(), _createBlock(_component_q_input, {
                            key: 0,
                            modelValue: _ctx.feedback,
                            "onUpdate:modelValue": $event => ((_ctx.feedback) = $event),
                            type: "textarea",
                            autogrow: "",
                            dense: "",
                            outlined: "",
                            autofocus: "",
                            label: _ctx.labels.planFeedback,
                            class: "q-mt-sm",
                            "data-assist-feedback": ""
                          }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]))
                        : _createCommentVNode("", true),
                      _createElementVNode("div", { class: "row q-gutter-xs q-mt-xs" }, [
                        (!_ctx.asking)
                          ? (_openBlock(), _createElementBlock(_Fragment, { key: 0 }, [
                              (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.next, (choice, at) => {
                                return (_openBlock(), _createBlock(_component_q_btn, {
                                  key: choice.mode,
                                  unelevated: "",
                                  "no-caps": "",
                                  dense: "",
                                  color: at ? undefined : 'primary',
                                  class: _normalizeClass(at ? 'm-btn-tonal' : undefined),
                                  label: choice.label,
                                  loading: _ctx.busy,
                                  disable: _ctx.editing && !_ctx.editedSteps.length,
                                  "data-assist-action": "approve",
                                  "data-mode": choice.mode,
                                  onClick: $event => (_ctx.approve(choice.mode))
                                }, null, 8, ["color", "class", "label", "loading", "disable", "data-mode", "onClick"]))
                              }), 128)),
                              _createVNode(_component_q_btn, {
                                flat: "",
                                "no-caps": "",
                                dense: "",
                                label: _ctx.labels.planKeep,
                                disable: _ctx.busy,
                                "data-assist-action": "reject",
                                onClick: $event => (_ctx.asking = true)
                              }, null, 8, ["label", "disable", "onClick"]),
                              (_ctx.plan && _ctx.plan.file && !_ctx.editing)
                                ? (_openBlock(), _createBlock(_component_q_btn, {
                                    key: 0,
                                    flat: "",
                                    "no-caps": "",
                                    dense: "",
                                    label: _ctx.labels.planEdit,
                                    disable: _ctx.busy,
                                    "data-assist-action": "plan-edit",
                                    onClick: _ctx.edit
                                  }, null, 8, ["label", "disable", "onClick"]))
                                : _createCommentVNode("", true),
                              (_ctx.editing)
                                ? (_openBlock(), _createBlock(_component_q_btn, {
                                    key: 1,
                                    flat: "",
                                    "no-caps": "",
                                    dense: "",
                                    label: _ctx.labels.planDiscardEdits,
                                    disable: _ctx.busy,
                                    "data-assist-action": "plan-edit-discard",
                                    onClick: _ctx.discard
                                  }, null, 8, ["label", "disable", "onClick"]))
                                : _createCommentVNode("", true)
                            ], 64))
                          : (_openBlock(), _createElementBlock(_Fragment, { key: 1 }, [
                              _createVNode(_component_q_btn, {
                                unelevated: "",
                                "no-caps": "",
                                dense: "",
                                color: "primary",
                                label: _ctx.labels.planKeep,
                                loading: _ctx.busy,
                                "data-assist-action": "reject-send",
                                onClick: _ctx.keepPlanning
                              }, null, 8, ["label", "loading", "onClick"]),
                              _createVNode(_component_q_btn, {
                                flat: "",
                                "no-caps": "",
                                dense: "",
                                label: _ctx.labels.cancel,
                                disable: _ctx.busy,
                                "data-assist-action": "reject-cancel",
                                onClick: _ctx.stopAsking
                              }, null, 8, ["label", "disable", "onClick"])
                            ], 64))
                      ])
                    ], 64))
                  : _createCommentVNode("", true),
                (_ctx.view.canGoOn)
                  ? (_openBlock(), _createBlock(_component_q_btn, {
                      key: 4,
                      unelevated: "",
                      "no-caps": "",
                      dense: "",
                      color: "primary",
                      class: "q-mt-xs",
                      label: _ctx.labels.planGoOn,
                      "data-assist-action": "plan-go-on",
                      onClick: _ctx.goOn
                    }, null, 8, ["label", "onClick"]))
                  : _createCommentVNode("", true)
              ], 8, ["data-state"]))
            }
        } },
        "m-assist-plan-file": { hash: "9b065eb1", make: function (Vue) {
            const { resolveComponent: _resolveComponent, createVNode: _createVNode, toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode } = Vue

            return function render(_ctx, _cache) {
              const _component_q_icon = _resolveComponent("q-icon")

              return (_ctx.url)
                ? (_openBlock(), _createElementBlock("a", {
                    key: 0,
                    class: "m-assist-plan-file",
                    href: _ctx.url,
                    title: _ctx.label + ': ' + _ctx.file,
                    "data-assist-plan-file": _ctx.file,
                    onClick: _ctx.open
                  }, [
                    _createVNode(_component_q_icon, {
                      name: "sym_o_description",
                      size: "xs"
                    }),
                    _createTextVNode(_toDisplayString(_ctx.short), 1)
                  ], 8, ["href", "title", "data-assist-plan-file", "onClick"]))
                : (_openBlock(), _createElementBlock("span", {
                    key: 1,
                    class: "m-assist-plan-file",
                    title: _ctx.file,
                    "data-assist-plan-file": _ctx.file
                  }, [
                    _createVNode(_component_q_icon, {
                      name: "sym_o_description",
                      size: "xs"
                    }),
                    _createTextVNode(_toDisplayString(_ctx.short), 1)
                  ], 8, ["title", "data-assist-plan-file"]))
            }
        } },
        "m-assist-settings": { hash: "b43dcd29", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, resolveComponent: _resolveComponent, createVNode: _createVNode, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, renderList: _renderList, Fragment: _Fragment, createTextVNode: _createTextVNode, withCtx: _withCtx, createBlock: _createBlock, normalizeClass: _normalizeClass, normalizeStyle: _normalizeStyle, withModifiers: _withModifiers, withKeys: _withKeys } = Vue

            return function render(_ctx, _cache) {
              const _component_q_space = _resolveComponent("q-space")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_separator = _resolveComponent("q-separator")
              const _component_q_tab = _resolveComponent("q-tab")
              const _component_q_badge = _resolveComponent("q-badge")
              const _component_q_tabs = _resolveComponent("q-tabs")
              const _component_q_spinner_dots = _resolveComponent("q-spinner-dots")
              const _component_q_input = _resolveComponent("q-input")
              const _component_q_select = _resolveComponent("q-select")
              const _component_q_toggle = _resolveComponent("q-toggle")
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_item_label = _resolveComponent("q-item-label")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_card = _resolveComponent("q-card")
              const _component_q_dialog = _resolveComponent("q-dialog")

              return (_openBlock(), _createBlock(_component_q_dialog, {
                "model-value": _ctx.st.open,
                "onUpdate:modelValue": _ctx.setOpen,
                maximized: _ctx.narrow,
                id: "m-assist-settings",
                "data-assist-self": "assist"
              }, {
                default: _withCtx(() => [
                  _createVNode(_component_q_card, {
                    class: "m-assist-settings column no-wrap",
                    style: _normalizeStyle(_ctx.narrow ? '' : 'width:960px;max-width:96vw;height:85vh;')
                  }, {
                    default: _withCtx(() => [
                      _createElementVNode("div", { class: "row items-center no-wrap q-px-md q-py-sm" }, [
                        _createElementVNode("div", { class: "text-h6" }, _toDisplayString(_ctx.labels.settingsTitle), 1),
                        _createVNode(_component_q_space),
                        _createVNode(_component_q_btn, {
                          flat: "",
                          round: "",
                          dense: "",
                          icon: "sym_o_close",
                          id: "m-assist-settings-close",
                          "aria-label": _ctx.labels.close,
                          onClick: _ctx.close
                        }, null, 8, ["aria-label", "onClick"])
                      ]),
                      _createElementVNode("div", {
                        class: "q-px-md q-pb-xs text-caption m-muted",
                        id: "m-assist-settings-note"
                      }, _toDisplayString(_ctx.labels.settingsNote), 1),
                      (_ctx.st.error)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 0,
                            class: "q-px-md q-pb-xs text-caption text-negative m-assist-pre",
                            id: "m-assist-settings-error"
                          }, _toDisplayString(_ctx.st.error), 1))
                        : _createCommentVNode("", true),
                      _createVNode(_component_q_separator),
                      _createElementVNode("div", {
                        class: _normalizeClass(["col no-wrap", _ctx.narrow ? 'column' : 'row']),
                        style: {"min-height":"0"}
                      }, [
                        _createVNode(_component_q_tabs, {
                          modelValue: _ctx.tab,
                          "onUpdate:modelValue": $event => ((_ctx.tab) = $event),
                          vertical: !_ctx.narrow,
                          dense: "",
                          "no-caps": "",
                          align: "left",
                          "active-color": "primary",
                          "indicator-color": "primary",
                          id: "m-assist-settings-tabs",
                          class: _normalizeClass(_ctx.narrow ? '' : 'm-assist-settings-tabs'),
                          style: _normalizeStyle(_ctx.narrow ? '' : 'min-width:180px;')
                        }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_tab, {
                              name: "general",
                              id: "m-assist-settings-tab-general",
                              label: _ctx.labels.settingsGeneral
                            }, null, 8, ["label"]),
                            (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.lists, (list) => {
                              return (_openBlock(), _createBlock(_component_q_tab, {
                                key: list.name,
                                name: list.name,
                                id: 'm-assist-settings-tab-' + list.name,
                                label: list.label
                              }, {
                                default: _withCtx(() => [
                                  (_ctx.offCount(list.name))
                                    ? (_openBlock(), _createBlock(_component_q_badge, {
                                        key: 0,
                                        color: "warning",
                                        "text-color": "dark",
                                        floating: ""
                                      }, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(_ctx.offCount(list.name)), 1)
                                        ]),
                                        _: 2
                                      }, 1024))
                                    : _createCommentVNode("", true)
                                ]),
                                _: 2
                              }, 1032, ["name", "id", "label"]))
                            }), 128))
                          ]),
                          _: 1
                        }, 8, ["modelValue", "onUpdate:modelValue", "vertical", "class", "style"]),
                        _createVNode(_component_q_separator, {
                          vertical: !_ctx.narrow
                        }, null, 8, ["vertical"]),
                        _createElementVNode("div", {
                          class: "col column no-wrap q-pa-sm",
                          style: {"min-height":"0","min-width":"0"}
                        }, [
                          (_ctx.st.loading && !_ctx.st.data)
                            ? (_openBlock(), _createElementBlock("div", {
                                key: 0,
                                class: "q-pa-md m-muted row items-center"
                              }, [
                                _createVNode(_component_q_spinner_dots, {
                                  size: "18px",
                                  class: "q-mr-xs"
                                }),
                                _createTextVNode(_toDisplayString(_ctx.labels.loading), 1)
                              ]))
                            : (!_ctx.isList)
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 1,
                                  class: "q-pa-sm",
                                  id: "m-assist-settings-general"
                                }, [
                                  (_ctx.nameInfo)
                                    ? (_openBlock(), _createElementBlock("div", {
                                        key: 0,
                                        class: "q-mb-md",
                                        style: {"max-width":"360px"}
                                      }, [
                                        _createVNode(_component_q_input, {
                                          dense: "",
                                          outlined: "",
                                          "model-value": _ctx.nameValue,
                                          "onUpdate:modelValue": _ctx.editName,
                                          onBlur: _ctx.saveName,
                                          onKeydown: _withKeys(_withModifiers(_ctx.saveName, ["prevent"]), ["enter"]),
                                          label: _ctx.labels.settingsName,
                                          placeholder: _ctx.nameInfo.default,
                                          maxlength: "32",
                                          for: "m-assist-settings-name",
                                          error: !!_ctx.st.nameError,
                                          "error-message": _ctx.st.nameError
                                        }, null, 8, ["model-value", "onUpdate:modelValue", "onBlur", "onKeydown", "label", "placeholder", "error", "error-message"]),
                                        _createElementVNode("div", { class: "text-caption m-muted" }, _toDisplayString(_ctx.labels.settingsNameNote), 1)
                                      ]))
                                    : _createCommentVNode("", true),
                                  (_ctx.turnsInfo)
                                    ? (_openBlock(), _createElementBlock("div", {
                                        key: 1,
                                        class: "q-mb-md",
                                        style: {"max-width":"360px"}
                                      }, [
                                        _createVNode(_component_q_select, {
                                          dense: "",
                                          outlined: "",
                                          "emit-value": "",
                                          "map-options": "",
                                          "model-value": _ctx.turnsInfo.value || 0,
                                          options: _ctx.turnsOptions,
                                          disable: _ctx.busy,
                                          label: _ctx.labels.settingsTurns,
                                          id: "m-assist-settings-turns",
                                          "onUpdate:modelValue": _ctx.setTurns,
                                          error: !!_ctx.st.turnsError,
                                          "error-message": _ctx.st.turnsError
                                        }, null, 8, ["model-value", "options", "disable", "label", "onUpdate:modelValue", "error", "error-message"]),
                                        _createElementVNode("div", { class: "text-caption m-muted" }, _toDisplayString(_ctx.labels.settingsTurnsNote), 1)
                                      ]))
                                    : _createCommentVNode("", true),
                                  (_ctx.screensInfo)
                                    ? (_openBlock(), _createElementBlock("div", {
                                        key: 2,
                                        class: "q-mb-md",
                                        style: {"max-width":"360px"}
                                      }, [
                                        _createVNode(_component_q_select, {
                                          dense: "",
                                          outlined: "",
                                          "emit-value": "",
                                          "map-options": "",
                                          "model-value": _ctx.screensInfo.value,
                                          options: _ctx.screensOptions,
                                          disable: _ctx.busy,
                                          label: _ctx.labels.settingsScreens,
                                          id: "m-assist-settings-screens",
                                          "onUpdate:modelValue": _ctx.setScreens,
                                          error: !!_ctx.st.screensError,
                                          "error-message": _ctx.st.screensError
                                        }, null, 8, ["model-value", "options", "disable", "label", "onUpdate:modelValue", "error", "error-message"]),
                                        _createElementVNode("div", { class: "text-caption m-muted" }, _toDisplayString(_ctx.labels.settingsScreensNote), 1)
                                      ]))
                                    : _createCommentVNode("", true),
                                  (_ctx.memoryOn)
                                    ? (_openBlock(), _createElementBlock("div", { key: 3 }, [
                                        _createVNode(_component_q_toggle, {
                                          "model-value": _ctx.memory.preference,
                                          label: _ctx.labels.remember,
                                          id: "m-assist-settings-memory",
                                          "onUpdate:modelValue": _ctx.setMemory
                                        }, null, 8, ["model-value", "label", "onUpdate:modelValue"])
                                      ]))
                                    : _createCommentVNode("", true),
                                  _createElementVNode("div", { class: "text-caption m-muted q-ml-xl q-mb-sm" }, _toDisplayString(_ctx.labels.memoryNote), 1),
                                  (_ctx.canvasOn)
                                    ? (_openBlock(), _createElementBlock("div", { key: 4 }, [
                                        _createVNode(_component_q_toggle, {
                                          "model-value": _ctx.canvasExternal,
                                          label: _ctx.labels.settingsCanvasExternal,
                                          id: "m-assist-settings-canvas-external",
                                          "onUpdate:modelValue": _ctx.setCanvasExternal
                                        }, null, 8, ["model-value", "label", "onUpdate:modelValue"])
                                      ]))
                                    : _createCommentVNode("", true),
                                  (_ctx.surfaces)
                                    ? (_openBlock(), _createElementBlock("div", {
                                        key: 5,
                                        class: "text-caption q-mt-md",
                                        id: "m-assist-settings-surfaces"
                                      }, _toDisplayString(_ctx.labels.settingsAppliesTo) + ": " + _toDisplayString(_ctx.surfaces), 1))
                                    : _createCommentVNode("", true)
                                ]))
                              : (_openBlock(), _createElementBlock(_Fragment, { key: 2 }, [
                                  _createElementVNode("div", { class: "row items-center no-wrap q-gutter-x-sm q-mb-xs" }, [
                                    _createVNode(_component_q_input, {
                                      "model-value": _ctx.st.filter[_ctx.tab],
                                      "onUpdate:modelValue": _ctx.setFilter,
                                      dense: "",
                                      outlined: "",
                                      clearable: "",
                                      class: "col",
                                      placeholder: _ctx.labels.settingsFilter,
                                      "aria-label": _ctx.labels.settingsFilter,
                                      for: "m-assist-settings-filter"
                                    }, {
                                      prepend: _withCtx(() => [
                                        _createVNode(_component_q_icon, {
                                          name: "sym_o_filter_list",
                                          size: "xs"
                                        })
                                      ]),
                                      _: 1
                                    }, 8, ["model-value", "onUpdate:modelValue", "placeholder", "aria-label"]),
                                    _createElementVNode("div", {
                                      class: "text-caption m-muted",
                                      id: "m-assist-settings-count",
                                      "data-on": _ctx.counts.on,
                                      "data-off": _ctx.counts.off
                                    }, _toDisplayString(_ctx.countText), 9, ["data-on", "data-off"])
                                  ]),
                                  _createElementVNode("div", { class: "row q-gutter-x-xs q-mb-xs" }, [
                                    _createVNode(_component_q_btn, {
                                      flat: "",
                                      dense: "",
                                      "no-caps": "",
                                      size: "sm",
                                      color: "primary",
                                      id: "m-assist-settings-all-on",
                                      label: _ctx.labels.settingsAllOn,
                                      disable: _ctx.busy || !_ctx.rows.length,
                                      onClick: $event => (_ctx.all(true))
                                    }, null, 8, ["label", "disable", "onClick"]),
                                    _createVNode(_component_q_btn, {
                                      flat: "",
                                      dense: "",
                                      "no-caps": "",
                                      size: "sm",
                                      color: "primary",
                                      id: "m-assist-settings-all-off",
                                      label: _ctx.labels.settingsAllOff,
                                      disable: _ctx.busy || !_ctx.rows.length,
                                      onClick: $event => (_ctx.all(false))
                                    }, null, 8, ["label", "disable", "onClick"])
                                  ]),
                                  _createVNode(_component_q_list, {
                                    dense: "",
                                    separator: "",
                                    bordered: "",
                                    class: "col scroll",
                                    id: "m-assist-settings-list",
                                    "data-list": _ctx.tab
                                  }, {
                                    default: _withCtx(() => [
                                      (!_ctx.rows.length)
                                        ? (_openBlock(), _createBlock(_component_q_item, { key: 0 }, {
                                            default: _withCtx(() => [
                                              _createVNode(_component_q_item_section, { class: "m-muted" }, {
                                                default: _withCtx(() => [
                                                  _createTextVNode(_toDisplayString(_ctx.labels.settingsEmpty), 1)
                                                ]),
                                                _: 1
                                              })
                                            ]),
                                            _: 1
                                          }))
                                        : _createCommentVNode("", true),
                                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.rows, (row) => {
                                        return (_openBlock(), _createElementBlock(_Fragment, {
                                          key: _ctx.id(row)
                                        }, [
                                          _createVNode(_component_q_item, {
                                            "data-assist-setting": _ctx.id(row),
                                            "data-on": row.on !== false ? 'true' : 'false',
                                            "data-locked": row.locked ? 'true' : undefined,
                                            "data-deny": row.deny ? 'true' : undefined
                                          }, {
                                            default: _withCtx(() => [
                                              _createVNode(_component_q_item_section, { side: "" }, {
                                                default: _withCtx(() => [
                                                  _createVNode(_component_q_toggle, {
                                                    dense: "",
                                                    "model-value": row.on !== false,
                                                    disable: !_ctx.editable(row),
                                                    "aria-label": _ctx.title(row),
                                                    "onUpdate:modelValue": $event => (_ctx.toggle(row, $event))
                                                  }, null, 8, ["model-value", "disable", "aria-label", "onUpdate:modelValue"])
                                                ]),
                                                _: 2
                                              }, 1024),
                                              _createVNode(_component_q_item_section, null, {
                                                default: _withCtx(() => [
                                                  _createVNode(_component_q_item_label, { lines: "1" }, {
                                                    default: _withCtx(() => [
                                                      _createTextVNode(_toDisplayString(_ctx.title(row)), 1)
                                                    ]),
                                                    _: 2
                                                  }, 1024),
                                                  (_ctx.caption(row))
                                                    ? (_openBlock(), _createBlock(_component_q_item_label, {
                                                        key: 0,
                                                        caption: "",
                                                        lines: "2"
                                                      }, {
                                                        default: _withCtx(() => [
                                                          _createTextVNode(_toDisplayString(_ctx.caption(row)), 1)
                                                        ]),
                                                        _: 2
                                                      }, 1024))
                                                    : _createCommentVNode("", true),
                                                  (row.why)
                                                    ? (_openBlock(), _createBlock(_component_q_item_label, {
                                                        key: 1,
                                                        caption: "",
                                                        class: "text-italic",
                                                        "data-assist-setting-why": ""
                                                      }, {
                                                        default: _withCtx(() => [
                                                          (row.locked)
                                                            ? (_openBlock(), _createBlock(_component_q_icon, {
                                                                key: 0,
                                                                name: "sym_o_lock",
                                                                size: "xs",
                                                                class: "q-mr-xs",
                                                                "aria-label": _ctx.labels.settingsLocked
                                                              }, null, 8, ["aria-label"]))
                                                            : (row.deny)
                                                              ? (_openBlock(), _createBlock(_component_q_icon, {
                                                                  key: 1,
                                                                  name: "sym_o_block",
                                                                  size: "xs",
                                                                  class: "q-mr-xs",
                                                                  "aria-label": _ctx.labels.settingsDeny
                                                                }, null, 8, ["aria-label"]))
                                                              : _createCommentVNode("", true),
                                                          _createTextVNode(_toDisplayString(row.why), 1)
                                                        ]),
                                                        _: 2
                                                      }, 1024))
                                                    : _createCommentVNode("", true)
                                                ]),
                                                _: 2
                                              }, 1024),
                                              (_ctx.tab === 'authorizations' && (row.members || []).length)
                                                ? (_openBlock(), _createBlock(_component_q_item_section, {
                                                    key: 0,
                                                    side: ""
                                                  }, {
                                                    default: _withCtx(() => [
                                                      _createVNode(_component_q_btn, {
                                                        flat: "",
                                                        round: "",
                                                        dense: "",
                                                        size: "sm",
                                                        icon: _ctx.expanded[_ctx.id(row)] ? 'sym_o_expand_less' : 'sym_o_expand_more',
                                                        "aria-label": _ctx.labels.settingsMembers,
                                                        "aria-expanded": _ctx.expanded[_ctx.id(row)] ? 'true' : 'false',
                                                        "data-assist-action": "settings-members",
                                                        onClick: $event => (_ctx.expand(row))
                                                      }, null, 8, ["icon", "aria-label", "aria-expanded", "onClick"])
                                                    ]),
                                                    _: 2
                                                  }, 1024))
                                                : _createCommentVNode("", true)
                                            ]),
                                            _: 2
                                          }, 1032, ["data-assist-setting", "data-on", "data-locked", "data-deny"]),
                                          (_ctx.expanded[_ctx.id(row)])
                                            ? (_openBlock(), _createBlock(_component_q_item, {
                                                key: 0,
                                                dense: "",
                                                class: "q-pl-xl",
                                                "data-assist-setting-members": _ctx.id(row)
                                              }, {
                                                default: _withCtx(() => [
                                                  _createVNode(_component_q_item_section, null, {
                                                    default: _withCtx(() => [
                                                      _createVNode(_component_q_item_label, { caption: "" }, {
                                                        default: _withCtx(() => [
                                                          _createTextVNode(_toDisplayString(_ctx.labels.settingsMembers), 1)
                                                        ]),
                                                        _: 1
                                                      }),
                                                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(row.members, (member, at) => {
                                                        return (_openBlock(), _createBlock(_component_q_item_label, {
                                                          key: at,
                                                          caption: "",
                                                          class: "m-assist-pre"
                                                        }, {
                                                          default: _withCtx(() => [
                                                            _createTextVNode(_toDisplayString(member.artifactType) + " " + _toDisplayString(member.artifactName) + _toDisplayString(member.pattern ? ' (' + _ctx.labels.settingsPattern + ')' : ''), 1)
                                                          ]),
                                                          _: 2
                                                        }, 1024))
                                                      }), 128))
                                                    ]),
                                                    _: 2
                                                  }, 1024)
                                                ]),
                                                _: 2
                                              }, 1032, ["data-assist-setting-members"]))
                                            : _createCommentVNode("", true)
                                        ], 64))
                                      }), 128))
                                    ]),
                                    _: 1
                                  }, 8, ["data-list"])
                                ], 64))
                        ])
                      ], 2)
                    ]),
                    _: 1
                  }, 8, ["style"])
                ]),
                _: 1
              }, 8, ["model-value", "onUpdate:modelValue", "maximized"]))
            }
        } },
        "m-assist-skill-editor": { hash: "30559212", make: function (Vue) {
            const { resolveComponent: _resolveComponent, createVNode: _createVNode, toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, createTextVNode: _createTextVNode, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, Fragment: _Fragment } = Vue

            return function render(_ctx, _cache) {
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_space = _resolveComponent("q-space")
              const _component_q_spinner_dots = _resolveComponent("q-spinner-dots")
              const _component_q_input = _resolveComponent("q-input")

              return (_openBlock(), _createElementBlock("div", {
                class: "m-assist-skill-editor column no-wrap q-pa-sm",
                id: "m-assist-skill-editor",
                "data-skill-id": _ctx.editor.skillId || undefined
              }, [
                _createElementVNode("div", { class: "row items-center no-wrap q-mb-xs" }, [
                  _createVNode(_component_q_btn, {
                    flat: "",
                    dense: "",
                    "no-caps": "",
                    icon: "sym_o_arrow_back",
                    label: _ctx.labels.back,
                    "data-assist-action": "skill-back",
                    onClick: _ctx.back
                  }, null, 8, ["label", "onClick"]),
                  _createVNode(_component_q_space),
                  _createElementVNode("div", { class: "text-subtitle2 ellipsis" }, _toDisplayString(_ctx.editor.title || _ctx.labels.skill), 1)
                ]),
                (_ctx.editor.loading)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 0,
                      class: "q-pa-md m-muted row items-center"
                    }, [
                      _createVNode(_component_q_spinner_dots, {
                        size: "18px",
                        class: "q-mr-xs"
                      }),
                      _createTextVNode(_toDisplayString(_ctx.editor.runId ? _ctx.labels.drafting : _ctx.labels.loading), 1)
                    ]))
                  : (_openBlock(), _createElementBlock(_Fragment, { key: 1 }, [
                      _createVNode(_component_q_input, {
                        modelValue: _ctx.editor.markdown,
                        "onUpdate:modelValue": $event => ((_ctx.editor.markdown) = $event),
                        type: "textarea",
                        outlined: "",
                        dense: "",
                        class: "m-assist-skill-text",
                        "input-class": "m-assist-skill-input",
                        for: "m-assist-skill-markdown"
                      }, null, 8, ["modelValue", "onUpdate:modelValue"]),
                      (_ctx.editor.errors)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 0,
                            class: "text-caption text-negative q-mt-xs m-assist-pre",
                            "data-assist-skill-errors": ""
                          }, _toDisplayString(_ctx.editor.errors), 1))
                        : _createCommentVNode("", true),
                      (_ctx.editor.saved)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 1,
                            class: "text-caption text-positive q-mt-xs",
                            "data-assist-skill-saved": ""
                          }, _toDisplayString(_ctx.labels.skillSaved) + ": " + _toDisplayString(_ctx.editor.saved.name) + _toDisplayString(_ctx.editor.saved.versionNum ? ' v' + _ctx.editor.saved.versionNum : ''), 1))
                        : _createCommentVNode("", true),
                      _createElementVNode("div", { class: "row q-gutter-xs q-mt-xs" }, [
                        _createVNode(_component_q_btn, {
                          unelevated: "",
                          dense: "",
                          "no-caps": "",
                          color: "primary",
                          label: _ctx.labels.save,
                          loading: _ctx.editor.saving,
                          disable: !_ctx.editor.markdown.trim(),
                          id: "m-assist-skill-save",
                          "data-assist-action": "skill-save",
                          onClick: _ctx.save
                        }, null, 8, ["label", "loading", "disable", "onClick"])
                      ])
                    ], 64))
              ], 8, ["data-skill-id"]))
            }
        } },
        "m-assist-skills": { hash: "fc1e0de7", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, createVNode: _createVNode, createBlock: _createBlock, renderList: _renderList, Fragment: _Fragment, withModifiers: _withModifiers } = Vue

            return function render(_ctx, _cache) {
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_item_label = _resolveComponent("q-item-label")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_list = _resolveComponent("q-list")

              return (_openBlock(), _createElementBlock("div", {
                class: "m-assist-skills scroll q-pa-sm",
                id: "m-assist-skills-pane"
              }, [
                _createElementVNode("div", { class: "text-subtitle2 q-mb-xs" }, _toDisplayString(_ctx.labels.mySkills), 1),
                (_ctx.pane.error)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 0,
                      class: "text-caption text-negative q-mb-xs m-assist-pre"
                    }, _toDisplayString(_ctx.pane.error), 1))
                  : _createCommentVNode("", true),
                _createVNode(_component_q_list, {
                  dense: "",
                  separator: "",
                  bordered: ""
                }, {
                  default: _withCtx(() => [
                    (!_ctx.pane.loading && !_ctx.pane.list.length)
                      ? (_openBlock(), _createBlock(_component_q_item, { key: 0 }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_item_section, { class: "m-muted" }, {
                              default: _withCtx(() => [
                                _createTextVNode(_toDisplayString(_ctx.labels.noSkills), 1)
                              ]),
                              _: 1
                            })
                          ]),
                          _: 1
                        }))
                      : _createCommentVNode("", true),
                    (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.pane.list, (skill) => {
                      return (_openBlock(), _createBlock(_component_q_item, {
                        key: skill.skillId,
                        clickable: "",
                        "data-assist-skill": skill.name,
                        "data-status": skill.status,
                        onClick: $event => (_ctx.open(skill))
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_item_section, null, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_item_label, { lines: "1" }, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(skill.title || skill.name), 1)
                                ]),
                                _: 2
                              }, 1024),
                              (skill.description)
                                ? (_openBlock(), _createBlock(_component_q_item_label, {
                                    key: 0,
                                    caption: "",
                                    lines: "2"
                                  }, {
                                    default: _withCtx(() => [
                                      _createTextVNode(_toDisplayString(skill.description), 1)
                                    ]),
                                    _: 2
                                  }, 1024))
                                : _createCommentVNode("", true),
                              _createVNode(_component_q_item_label, { caption: "" }, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(skill.name) + " · " + _toDisplayString(skill.status), 1),
                                  (skill.provenance === 'learned')
                                    ? (_openBlock(), _createElementBlock("span", { key: 0 }, " · " + _toDisplayString(_ctx.labels.learned), 1))
                                    : _createCommentVNode("", true),
                                  (skill.shared)
                                    ? (_openBlock(), _createElementBlock("span", { key: 1 }, " · " + _toDisplayString(_ctx.labels.shared), 1))
                                    : _createCommentVNode("", true)
                                ]),
                                _: 2
                              }, 1024)
                            ]),
                            _: 2
                          }, 1024),
                          _createVNode(_component_q_item_section, { side: "" }, {
                            default: _withCtx(() => [
                              _createElementVNode("div", { class: "row no-wrap" }, [
                                (skill.status !== 'retired' && !skill.shared)
                                  ? (_openBlock(), _createBlock(_component_q_btn, {
                                      key: 0,
                                      flat: "",
                                      dense: "",
                                      "no-caps": "",
                                      size: "sm",
                                      label: _ctx.labels.share,
                                      loading: _ctx.busy(skill),
                                      "data-assist-action": "skill-share",
                                      onClick: _withModifiers($event => (_ctx.op('share', skill)), ["stop"])
                                    }, null, 8, ["label", "loading", "onClick"]))
                                  : _createCommentVNode("", true),
                                (skill.status !== 'retired')
                                  ? (_openBlock(), _createBlock(_component_q_btn, {
                                      key: 1,
                                      flat: "",
                                      dense: "",
                                      "no-caps": "",
                                      size: "sm",
                                      color: "negative",
                                      label: _ctx.labels.retire,
                                      disable: _ctx.busy(skill),
                                      "data-assist-action": "skill-retire",
                                      onClick: _withModifiers($event => (_ctx.op('retire', skill)), ["stop"])
                                    }, null, 8, ["label", "disable", "onClick"]))
                                  : _createCommentVNode("", true)
                              ])
                            ]),
                            _: 2
                          }, 1024)
                        ]),
                        _: 2
                      }, 1032, ["data-assist-skill", "data-status", "onClick"]))
                    }), 128))
                  ]),
                  _: 1
                })
              ]))
            }
        } },
        "m-assist-step-auto": { hash: "cddf3ce2", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, createTextVNode: _createTextVNode, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, createVNode: _createVNode, createBlock: _createBlock } = Vue

            return function render(_ctx, _cache) {
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_btn = _resolveComponent("q-btn")

              return (_ctx.decided === 'approve')
                ? (_openBlock(), _createElementBlock("div", {
                    key: 0,
                    class: "m-assist-step-mode",
                    "data-assist-auto": "approve"
                  }, [
                    _createElementVNode("span", {
                      class: "m-assist-auto-mark",
                      title: _ctx.rule
                    }, _toDisplayString(_ctx.labels.autoMark), 9, ["title"]),
                    _createTextVNode(" " + _toDisplayString(_ctx.reason), 1)
                  ]))
                : (_ctx.decided === 'deny')
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 1,
                      class: "m-assist-step-mode",
                      "data-assist-auto": "deny"
                    }, [
                      _createTextVNode(_toDisplayString(_ctx.labels.autoDenied) + ": " + _toDisplayString(_ctx.reason) + " ", 1),
                      (_ctx.approval.allowedOnce)
                        ? (_openBlock(), _createElementBlock("span", {
                            key: 0,
                            class: "m-muted",
                            "data-assist-auto-allowed": ""
                          }, _toDisplayString(_ctx.labels.autoAllowed), 1))
                        : (_openBlock(), _createBlock(_component_q_btn, {
                            key: 1,
                            flat: "",
                            dense: "",
                            "no-caps": "",
                            size: "sm",
                            label: _ctx.labels.autoAllowOnce,
                            loading: _ctx.busy,
                            "data-assist-action": "allow-once",
                            onClick: _ctx.allow
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_tooltip, null, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.labels.autoAllowOnceNote), 1)
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["label", "loading", "onClick"]))
                    ]))
                  : (_ctx.approval.once)
                    ? (_openBlock(), _createElementBlock("div", {
                        key: 2,
                        class: "m-assist-step-mode",
                        "data-assist-auto": "once"
                      }, _toDisplayString(_ctx.labels.autoAllowed), 1))
                    : _createCommentVNode("", true)
            }
        } },
        "m-assist-step-mode": { hash: "5420b7ff", make: function (Vue) {
            const { toDisplayString: _toDisplayString, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, renderList: _renderList, Fragment: _Fragment, resolveComponent: _resolveComponent, createBlock: _createBlock } = Vue

            return function render(_ctx, _cache) {
              const _component_m_assist_plan_file = _resolveComponent("m-assist-plan-file")
              const _component_m_assist_step_auto = _resolveComponent("m-assist-step-auto")

              return (_ctx.result.planRefused)
                ? (_openBlock(), _createElementBlock("div", {
                    key: 0,
                    class: "m-assist-step-mode",
                    "data-assist-plan-refused": ""
                  }, _toDisplayString(_ctx.labels.modeRefused), 1))
                : (_ctx.files.length)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 1,
                      class: "m-assist-step-mode"
                    }, [
                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.files, (file) => {
                        return (_openBlock(), _createBlock(_component_m_assist_plan_file, {
                          key: file,
                          file: file
                        }, null, 8, ["file"]))
                      }), 128))
                    ]))
                  : (_ctx.approval && (_ctx.approval.auto || _ctx.approval.once))
                    ? (_openBlock(), _createBlock(_component_m_assist_step_auto, {
                        key: 2,
                        approval: _ctx.approval
                      }, null, 8, ["approval"]))
                    : _createCommentVNode("", true)
            }
        } },
        "m-assist-tasks": { hash: "e6fbda68", make: function (Vue) {
            const { toDisplayString: _toDisplayString, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, renderList: _renderList, Fragment: _Fragment, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, createVNode: _createVNode, createBlock: _createBlock, createElementVNode: _createElementVNode } = Vue

            return function render(_ctx, _cache) {
              const _component_q_item_label = _resolveComponent("q-item-label")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_list = _resolveComponent("q-list")

              return (_openBlock(), _createElementBlock("div", {
                class: "m-assist-tasks scroll",
                id: "m-assist-tasks-pane"
              }, [
                (!_ctx.groups.length)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 0,
                      class: "q-pa-md m-muted"
                    }, _toDisplayString(_ctx.labels.nothingWaiting), 1))
                  : _createCommentVNode("", true),
                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.groups, (group) => {
                  return (_openBlock(), _createElementBlock(_Fragment, {
                    key: group.key
                  }, [
                    _createVNode(_component_q_item_label, {
                      header: "",
                      class: "q-pb-xs"
                    }, {
                      default: _withCtx(() => [
                        _createTextVNode(_toDisplayString(group.label), 1)
                      ]),
                      _: 2
                    }, 1024),
                    _createVNode(_component_q_list, {
                      dense: "",
                      separator: ""
                    }, {
                      default: _withCtx(() => [
                        (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(group.items, (item) => {
                          return (_openBlock(), _createBlock(_component_q_item, {
                            key: (item.approvalId || item.questionId || item.handoffId || item.runId) + group.key,
                            "data-assist-task": item.kind
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_item_section, null, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_item_label, { lines: "2" }, {
                                    default: _withCtx(() => [
                                      _createTextVNode(_toDisplayString(item.summary || item.conversationTitle || item.runId), 1)
                                    ]),
                                    _: 2
                                  }, 1024),
                                  _createVNode(_component_q_item_label, {
                                    caption: "",
                                    lines: "1"
                                  }, {
                                    default: _withCtx(() => [
                                      _createTextVNode(_toDisplayString(item.conversationTitle) + _toDisplayString(item.surface ? ' · ' + item.surface : '') + _toDisplayString(item.errorText ? ' · ' + item.errorText : ''), 1)
                                    ]),
                                    _: 2
                                  }, 1024)
                                ]),
                                _: 2
                              }, 1024),
                              _createVNode(_component_q_item_section, {
                                side: "",
                                class: "row no-wrap"
                              }, {
                                default: _withCtx(() => [
                                  _createElementVNode("div", { class: "row no-wrap" }, [
                                    _createVNode(_component_q_btn, {
                                      flat: "",
                                      dense: "",
                                      "no-caps": "",
                                      size: "sm",
                                      color: "primary",
                                      label: _ctx.labels.open,
                                      onClick: $event => (_ctx.openOne(item))
                                    }, null, 8, ["label", "onClick"]),
                                    (group.key === 'running')
                                      ? (_openBlock(), _createBlock(_component_q_btn, {
                                          key: 0,
                                          flat: "",
                                          dense: "",
                                          "no-caps": "",
                                          size: "sm",
                                          label: _ctx.labels.stop,
                                          onClick: $event => (_ctx.cancel(item))
                                        }, null, 8, ["label", "onClick"]))
                                      : _createCommentVNode("", true)
                                  ])
                                ]),
                                _: 2
                              }, 1024)
                            ]),
                            _: 2
                          }, 1032, ["data-assist-task"]))
                        }), 128))
                      ]),
                      _: 2
                    }, 1024)
                  ], 64))
                }), 128))
              ]))
            }
        } },
        "m-assist-thread": { hash: "4d1134a6", make: function (Vue) {
            const { resolveComponent: _resolveComponent, createVNode: _createVNode, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, toDisplayString: _toDisplayString, renderList: _renderList, Fragment: _Fragment, createTextVNode: _createTextVNode, withCtx: _withCtx, createBlock: _createBlock, createElementVNode: _createElementVNode, withModifiers: _withModifiers, withKeys: _withKeys } = Vue

            return function render(_ctx, _cache) {
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_chip = _resolveComponent("q-chip")
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_m_assist_images = _resolveComponent("m-assist-images")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_m_assist_markdown = _resolveComponent("m-assist-markdown")
              const _component_q_spinner = _resolveComponent("q-spinner")
              const _component_m_assist_step_mode = _resolveComponent("m-assist-step-mode")
              const _component_m_assist_card = _resolveComponent("m-assist-card")
              const _component_q_input = _resolveComponent("q-input")

              return (_openBlock(), _createElementBlock("div", {
                class: "m-assist-thread scroll q-pa-sm",
                id: "m-assist-thread",
                role: "log",
                "aria-busy": _ctx.streaming ? 'true' : 'false',
                onScroll: _ctx.onScroll
              }, [
                _createElementVNode("div", {
                  ref: "rows",
                  class: "m-assist-thread-rows"
                }, [
                  (_ctx.convo.hasEarlier)
                    ? (_openBlock(), _createElementBlock("div", {
                        key: 0,
                        class: "text-center q-mb-sm"
                      }, [
                        _createVNode(_component_q_btn, {
                          flat: "",
                          dense: "",
                          "no-caps": "",
                          size: "sm",
                          label: _ctx.labels.earlier,
                          onClick: _ctx.earlier
                        }, null, 8, ["label", "onClick"])
                      ]))
                    : _createCommentVNode("", true),
                  (!_ctx.rows.length && !_ctx.loose.length)
                    ? (_openBlock(), _createElementBlock("div", {
                        key: 1,
                        class: "m-assist-empty text-center q-pa-lg m-muted",
                        id: "m-assist-empty"
                      }, [
                        _createTextVNode(_toDisplayString(_ctx.labels.empty), 1),
                        (_ctx.prompts.length)
                          ? (_openBlock(), _createElementBlock("div", {
                              key: 0,
                              class: "q-mt-md m-assist-prompts",
                              id: "m-assist-prompts-empty"
                            }, [
                              (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.prompts, (prompt, index) => {
                                return (_openBlock(), _createBlock(_component_q_chip, {
                                  key: prompt.promptId || index,
                                  clickable: "",
                                  dense: "",
                                  icon: prompt.send ? 'sym_o_send' : undefined,
                                  "data-assist-prompt": "",
                                  "data-send": prompt.send ? 'true' : 'false',
                                  onClick: $event => (_ctx.choosePrompt(prompt))
                                }, {
                                  default: _withCtx(() => [
                                    _createTextVNode(_toDisplayString(prompt.label || prompt.text), 1)
                                  ]),
                                  _: 2
                                }, 1032, ["icon", "data-send", "onClick"]))
                              }), 128))
                            ]))
                          : _createCommentVNode("", true)
                      ]))
                    : _createCommentVNode("", true),
                  (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.rows, (row) => {
                    return (_openBlock(), _createElementBlock(_Fragment, {
                      key: row.key
                    }, [
                      (row.kind === 'user')
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 0,
                            class: "m-assist-user q-mb-sm",
                            "data-assist-item": "user",
                            "data-assist-local": row.local || undefined
                          }, [
                            _createElementVNode("div", { class: "m-assist-bubble" }, [
                              (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(row.segments, (segment, index) => {
                                return (_openBlock(), _createElementBlock(_Fragment, { key: index }, [
                                  (segment.text !== undefined)
                                    ? (_openBlock(), _createElementBlock("span", {
                                        key: 0,
                                        class: "m-assist-pre"
                                      }, _toDisplayString(segment.text), 1))
                                    : (_openBlock(), _createBlock(_component_q_chip, {
                                        key: 1,
                                        dense: "",
                                        square: "",
                                        size: "sm",
                                        icon: "sym_o_link",
                                        class: "m-assist-record-chip"
                                      }, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(segment.chip.label), 1)
                                        ]),
                                        _: 2
                                      }, 1024))
                                ], 64))
                              }), 128))
                            ]),
                            (row.files && row.files.length)
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 0,
                                  class: "row justify-end q-gutter-xs q-mt-xs m-assist-files"
                                }, [
                                  (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(row.files, (file) => {
                                    return (_openBlock(), _createElementBlock("a", {
                                      key: file.attachmentId,
                                      class: "m-assist-file",
                                      href: _ctx.attachmentUrl(file.attachmentId),
                                      download: file.fileName || true,
                                      target: "_blank",
                                      rel: "noopener",
                                      "data-assist-file": file.attachmentId,
                                      title: file.mediaType
                                    }, [
                                      _createVNode(_component_q_icon, {
                                        name: "sym_o_attach_file",
                                        size: "xs"
                                      }),
                                      _createTextVNode(_toDisplayString(file.fileName) + " ", 1),
                                      _createElementVNode("span", { class: "m-muted" }, _toDisplayString(_ctx.sizeText(file.size)), 1)
                                    ], 8, ["href", "download", "data-assist-file", "title"]))
                                  }), 128))
                                ]))
                              : _createCommentVNode("", true),
                            (row.images && row.images.length)
                              ? (_openBlock(), _createBlock(_component_m_assist_images, {
                                  key: 1,
                                  class: "justify-end",
                                  images: row.images
                                }, null, 8, ["images"]))
                              : _createCommentVNode("", true),
                            (row.local === 'sending')
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 2,
                                  class: "text-caption m-muted text-right"
                                }, _toDisplayString(_ctx.labels.sending), 1))
                              : (row.local === 'failed')
                                ? (_openBlock(), _createElementBlock("div", {
                                    key: 3,
                                    class: "text-caption text-negative text-right"
                                  }, [
                                    _createTextVNode(_toDisplayString(_ctx.labels.notSent) + _toDisplayString(row.error ? ': ' + row.error : ''), 1),
                                    _createVNode(_component_q_btn, {
                                      flat: "",
                                      dense: "",
                                      "no-caps": "",
                                      size: "sm",
                                      label: _ctx.labels.retry,
                                      "data-assist-action": "resend",
                                      onClick: $event => (_ctx.resend(row))
                                    }, null, 8, ["label", "onClick"]),
                                    _createVNode(_component_q_btn, {
                                      flat: "",
                                      dense: "",
                                      round: "",
                                      size: "sm",
                                      icon: "sym_o_close",
                                      "aria-label": _ctx.labels.discard,
                                      onClick: $event => (_ctx.drop(row))
                                    }, {
                                      default: _withCtx(() => [
                                        _createVNode(_component_q_tooltip, null, {
                                          default: _withCtx(() => [
                                            _createTextVNode(_toDisplayString(_ctx.labels.discard), 1)
                                          ]),
                                          _: 1
                                        })
                                      ]),
                                      _: 1
                                    }, 8, ["aria-label", "onClick"])
                                  ]))
                                : _createCommentVNode("", true)
                          ], 8, ["data-assist-local"]))
                        : (row.kind === 'text')
                          ? (_openBlock(), _createElementBlock("div", {
                              key: 1,
                              class: "m-assist-answer q-mb-sm",
                              "data-assist-item": "assistant",
                              "data-message-id": row.messageId
                            }, [
                              _createVNode(_component_m_assist_markdown, {
                                text: row.text,
                                invented: row.invented,
                                chips: row.chips,
                                streaming: row.streaming,
                                "run-id": row.runId ? String(row.runId) : null
                              }, null, 8, ["text", "invented", "chips", "streaming", "run-id"]),
                              (!row.streaming && row.messageId && row.text)
                                ? (_openBlock(), _createElementBlock("div", {
                                    key: 0,
                                    class: "row items-center no-wrap m-assist-actions"
                                  }, [
                                    _createVNode(_component_q_btn, {
                                      flat: "",
                                      round: "",
                                      dense: "",
                                      size: "xs",
                                      icon: "sym_o_content_copy",
                                      "aria-label": _ctx.labels.copy,
                                      onClick: $event => (_ctx.copy(row.text))
                                    }, null, 8, ["aria-label", "onClick"]),
                                    (_ctx.canRead)
                                      ? (_openBlock(), _createBlock(_component_q_btn, {
                                          key: 0,
                                          flat: "",
                                          round: "",
                                          dense: "",
                                          size: "xs",
                                          icon: _ctx.reading && _ctx.reading.key === row.key ? 'sym_o_stop_circle' : 'sym_o_volume_up',
                                          "data-assist-action": "read-aloud",
                                          "aria-label": _ctx.reading && _ctx.reading.key === row.key ? _ctx.labels.stopReading : _ctx.labels.readAloud,
                                          onClick: $event => (_ctx.readAloud(row))
                                        }, {
                                          default: _withCtx(() => [
                                            _createVNode(_component_q_tooltip, null, {
                                              default: _withCtx(() => [
                                                _createTextVNode(_toDisplayString(_ctx.reading && _ctx.reading.key === row.key ? _ctx.labels.stopReading : _ctx.labels.readAloud), 1)
                                              ]),
                                              _: 2
                                            }, 1024)
                                          ]),
                                          _: 2
                                        }, 1032, ["icon", "aria-label", "onClick"]))
                                      : _createCommentVNode("", true),
                                    _createVNode(_component_q_btn, {
                                      flat: "",
                                      round: "",
                                      dense: "",
                                      size: "xs",
                                      icon: "sym_o_thumb_up",
                                      color: row.feedback && row.feedback.rating === 'up' ? 'primary' : undefined,
                                      "aria-label": _ctx.labels.up,
                                      onClick: $event => (_ctx.rate(row, 'up'))
                                    }, null, 8, ["color", "aria-label", "onClick"]),
                                    _createVNode(_component_q_btn, {
                                      flat: "",
                                      round: "",
                                      dense: "",
                                      size: "xs",
                                      icon: "sym_o_thumb_down",
                                      color: row.feedback && row.feedback.rating === 'down' ? 'negative' : undefined,
                                      "aria-label": _ctx.labels.down,
                                      onClick: $event => (_ctx.rate(row, 'down'))
                                    }, null, 8, ["color", "aria-label", "onClick"]),
                                    (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.responseActions, (action) => {
                                      return (_openBlock(), _createBlock(_component_q_btn, {
                                        key: action.key,
                                        flat: "",
                                        round: "",
                                        dense: "",
                                        size: "xs",
                                        icon: action.icon || 'sym_o_bolt',
                                        "aria-label": action.label,
                                        "data-assist-response-action": action.key,
                                        onClick: $event => (_ctx.respond(action, row))
                                      }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_tooltip, null, {
                                            default: _withCtx(() => [
                                              _createTextVNode(_toDisplayString(action.label), 1)
                                            ]),
                                            _: 2
                                          }, 1024)
                                        ]),
                                        _: 2
                                      }, 1032, ["icon", "aria-label", "data-assist-response-action", "onClick"]))
                                    }), 128)),
                                    (_ctx.codeOf(row))
                                      ? (_openBlock(true), _createElementBlock(_Fragment, { key: 1 }, _renderList(_ctx.codeActions, (action) => {
                                          return (_openBlock(), _createBlock(_component_q_btn, {
                                            key: action.key,
                                            flat: "",
                                            "no-caps": "",
                                            dense: "",
                                            size: "xs",
                                            icon: action.icon || 'sym_o_code',
                                            label: action.label,
                                            "data-assist-code-action": action.key,
                                            onClick: $event => (_ctx.runCode(action, row))
                                          }, null, 8, ["icon", "label", "data-assist-code-action", "onClick"]))
                                        }), 128))
                                      : _createCommentVNode("", true)
                                  ]))
                                : _createCommentVNode("", true)
                            ], 8, ["data-message-id"]))
                          : (row.kind === 'reasoning' || row.kind === 'thinking')
                            ? (_openBlock(), _createElementBlock("div", {
                                key: 2,
                                class: "m-assist-thought text-caption m-muted q-mb-xs",
                                "data-assist-item": "reasoning"
                              }, [
                                _createElementVNode("span", {
                                  class: "cursor-pointer",
                                  onClick: $event => (_ctx.toggleStep(row.key))
                                }, [
                                  _createVNode(_component_q_icon, {
                                    name: "sym_o_psychology",
                                    size: "xs"
                                  }),
                                  _createTextVNode(" " + _toDisplayString(_ctx.labels.thought), 1)
                                ], 8, ["onClick"]),
                                (_ctx.openSteps[row.key] || row.kind === 'thinking')
                                  ? (_openBlock(), _createElementBlock("div", {
                                      key: 0,
                                      class: "m-assist-pre q-pl-md"
                                    }, _toDisplayString(row.text), 1))
                                  : _createCommentVNode("", true)
                              ]))
                            : (row.kind === 'step')
                              ? (_openBlock(), _createElementBlock(_Fragment, { key: 3 }, [
                                  _createElementVNode("div", {
                                    class: "m-assist-step text-caption q-mb-xs",
                                    "data-assist-item": "step",
                                    "data-tool": row.name,
                                    "data-status": row.status
                                  }, [
                                    _createElementVNode("div", {
                                      class: "row items-center no-wrap cursor-pointer",
                                      onClick: $event => (_ctx.toggleStep(row.key))
                                    }, [
                                      (row.status === 'running')
                                        ? (_openBlock(), _createBlock(_component_q_spinner, {
                                            key: 0,
                                            size: "14px",
                                            class: "q-mr-xs"
                                          }))
                                        : (_openBlock(), _createBlock(_component_q_icon, {
                                            key: 1,
                                            name: _ctx.stepIcon(row.status),
                                            size: "xs",
                                            color: row.isError ? 'negative' : undefined,
                                            class: "q-mr-xs"
                                          }, null, 8, ["name", "color"])),
                                      _createElementVNode("span", {
                                        class: "ellipsis",
                                        title: row.title
                                      }, _toDisplayString(row.title), 9, ["title"]),
                                      (row.brief)
                                        ? (_openBlock(), _createElementBlock("span", {
                                            key: 2,
                                            class: "m-assist-step-brief q-pl-sm"
                                          }, _toDisplayString(row.brief), 1))
                                        : _createCommentVNode("", true)
                                    ], 8, ["onClick"]),
                                    (row.output)
                                      ? (_openBlock(), _createElementBlock("div", {
                                          key: 0,
                                          class: "m-assist-step-output ellipsis",
                                          "aria-hidden": "true"
                                        }, _toDisplayString(row.output), 1))
                                      : _createCommentVNode("", true),
                                    (row.images && row.images.length)
                                      ? (_openBlock(), _createBlock(_component_m_assist_images, {
                                          key: 1,
                                          images: row.images
                                        }, null, 8, ["images"]))
                                      : _createCommentVNode("", true),
                                    (_ctx.openSteps[row.key])
                                      ? (_openBlock(), _createElementBlock("div", {
                                          key: 2,
                                          class: "m-assist-step-detail q-pl-md"
                                        }, [
                                          _createElementVNode("div", { class: "m-assist-pre" }, _toDisplayString(row.arguments), 1),
                                          (row.result)
                                            ? (_openBlock(), _createElementBlock("div", {
                                                key: 0,
                                                class: "m-assist-pre q-mt-xs"
                                              }, _toDisplayString(row.result), 1))
                                            : _createCommentVNode("", true),
                                          _createVNode(_component_q_btn, {
                                            flat: "",
                                            dense: "",
                                            "no-caps": "",
                                            size: "xs",
                                            icon: "sym_o_content_copy",
                                            label: _ctx.labels.copy,
                                            onClick: $event => (_ctx.copy(row.arguments + '\n' + row.result))
                                          }, null, 8, ["label", "onClick"])
                                        ]))
                                      : _createCommentVNode("", true),
                                    (_ctx.modesOn)
                                      ? (_openBlock(), _createBlock(_component_m_assist_step_mode, {
                                          key: 3,
                                          "tool-call-id": row.toolCallId,
                                          approval: _ctx.approvalsByCall[row.toolCallId]
                                        }, null, 8, ["tool-call-id", "approval"]))
                                      : _createCommentVNode("", true)
                                  ], 8, ["data-tool", "data-status"]),
                                  (_ctx.cardsByCall[row.toolCallId])
                                    ? (_openBlock(), _createBlock(_component_m_assist_card, {
                                        key: 0,
                                        kind: "approval",
                                        card: _ctx.cardsByCall[row.toolCallId]
                                      }, null, 8, ["card"]))
                                    : _createCommentVNode("", true)
                                ], 64))
                              : (row.kind === 'done')
                                ? (_openBlock(), _createElementBlock("div", {
                                    key: 4,
                                    class: "m-assist-done text-caption m-muted q-mb-sm",
                                    "data-assist-item": "done",
                                    "data-state": row.state
                                  }, [
                                    (row.failed)
                                      ? (_openBlock(), _createElementBlock("span", {
                                          key: 0,
                                          class: "text-negative"
                                        }, _toDisplayString(row.errorText || row.errorCode || _ctx.labels.errorTitle), 1))
                                      : _createCommentVNode("", true),
                                    _createTextVNode(_toDisplayString(_ctx.doneText(row)), 1),
                                    (row.failed)
                                      ? (_openBlock(), _createBlock(_component_q_btn, {
                                          key: 1,
                                          flat: "",
                                          dense: "",
                                          "no-caps": "",
                                          size: "sm",
                                          label: _ctx.labels.retry,
                                          "data-assist-action": "retry",
                                          onClick: _ctx.retry
                                        }, null, 8, ["label", "onClick"]))
                                      : _createCommentVNode("", true),
                                    (row.completed && _ctx.saveSkillOn)
                                      ? (_openBlock(), _createBlock(_component_q_btn, {
                                          key: 2,
                                          flat: "",
                                          dense: "",
                                          "no-caps": "",
                                          size: "sm",
                                          icon: "sym_o_school",
                                          label: _ctx.labels.saveSkill,
                                          "data-assist-action": "save-skill",
                                          onClick: $event => (_ctx.saveSkill(row))
                                        }, null, 8, ["label", "onClick"]))
                                      : _createCommentVNode("", true)
                                  ], 8, ["data-state"]))
                                : (row.kind === 'queued')
                                  ? (_openBlock(), _createElementBlock("div", {
                                      key: 5,
                                      class: "m-assist-user m-assist-queued q-mb-sm",
                                      "data-assist-item": "queued",
                                      "data-input-id": row.inputId
                                    }, [
                                      (_ctx.editing === row.key)
                                        ? (_openBlock(), _createElementBlock("div", {
                                            key: 0,
                                            class: "m-assist-queued-edit"
                                          }, [
                                            _createVNode(_component_q_input, {
                                              modelValue: _ctx.editText,
                                              "onUpdate:modelValue": $event => ((_ctx.editText) = $event),
                                              type: "textarea",
                                              autogrow: "",
                                              dense: "",
                                              outlined: "",
                                              autofocus: "",
                                              "data-assist-queued-text": "",
                                              onPaste: _ctx.pasteQueued,
                                              onKeydown: [
                                                _withKeys(_withModifiers($event => (_ctx.saveQueued(row)), ["exact","prevent"]), ["enter"]),
                                                _withKeys(_withModifiers($event => (_ctx.editing = null), ["prevent","stop"]), ["esc"])
                                              ]
                                            }, null, 8, ["modelValue", "onUpdate:modelValue", "onPaste", "onKeydown"]),
                                            _createElementVNode("div", { class: "row justify-end q-gutter-xs q-mt-xs" }, [
                                              _createVNode(_component_q_btn, {
                                                flat: "",
                                                dense: "",
                                                "no-caps": "",
                                                size: "sm",
                                                label: _ctx.labels.cancel,
                                                onClick: $event => (_ctx.editing = null)
                                              }, null, 8, ["label", "onClick"]),
                                              _createVNode(_component_q_btn, {
                                                unelevated: "",
                                                dense: "",
                                                "no-caps": "",
                                                size: "sm",
                                                color: "primary",
                                                label: _ctx.labels.save,
                                                loading: _ctx.busyQueued(row),
                                                disable: !_ctx.editText.trim(),
                                                "data-assist-action": "queued-save",
                                                onClick: $event => (_ctx.saveQueued(row))
                                              }, null, 8, ["label", "loading", "disable", "onClick"])
                                            ])
                                          ]))
                                        : (_openBlock(), _createElementBlock("div", {
                                            key: 1,
                                            class: "m-assist-bubble"
                                          }, [
                                            _createElementVNode("span", { class: "m-assist-pre" }, _toDisplayString(row.text), 1)
                                          ])),
                                      _createElementVNode("div", { class: "text-caption m-muted text-right" }, [
                                        _createTextVNode(_toDisplayString(_ctx.labels.queued), 1),
                                        (row.inputId && _ctx.queuedOn && _ctx.editing !== row.key)
                                          ? (_openBlock(), _createElementBlock(_Fragment, { key: 0 }, [
                                              _createVNode(_component_q_btn, {
                                                flat: "",
                                                dense: "",
                                                "no-caps": "",
                                                size: "sm",
                                                label: _ctx.labels.edit,
                                                "data-assist-action": "queued-edit",
                                                onClick: $event => (_ctx.editQueued(row))
                                              }, null, 8, ["label", "onClick"]),
                                              _createVNode(_component_q_btn, {
                                                flat: "",
                                                dense: "",
                                                "no-caps": "",
                                                size: "sm",
                                                label: _ctx.labels.cancel,
                                                loading: _ctx.busyQueued(row),
                                                "data-assist-action": "queued-cancel",
                                                onClick: $event => (_ctx.cancelQueued(row))
                                              }, null, 8, ["label", "loading", "onClick"])
                                            ], 64))
                                          : _createCommentVNode("", true)
                                      ])
                                    ], 8, ["data-input-id"]))
                                  : (row.kind === 'note' && row.memoryId)
                                    ? (_openBlock(), _createElementBlock("div", {
                                        key: 6,
                                        class: "m-assist-note text-caption q-mb-sm row items-center no-wrap",
                                        "data-assist-item": "note",
                                        "data-assist-remembered": row.memoryId
                                      }, [
                                        _createElementVNode("span", { class: "col" }, _toDisplayString(row.forgotten ? _ctx.labels.forgotten : _ctx.labels.remembered) + ": " + _toDisplayString(row.remembered), 1),
                                        (!row.forgotten)
                                          ? (_openBlock(), _createBlock(_component_q_btn, {
                                              key: 0,
                                              flat: "",
                                              dense: "",
                                              "no-caps": "",
                                              size: "sm",
                                              color: "primary",
                                              label: _ctx.labels.forget,
                                              "data-assist-action": "remembered-forget",
                                              onClick: $event => (_ctx.forgetRemembered(row))
                                            }, null, 8, ["label", "onClick"]))
                                          : _createCommentVNode("", true)
                                      ], 8, ["data-assist-remembered"]))
                                    : (row.kind === 'note' && row.lessonId)
                                      ? (_openBlock(), _createElementBlock("div", {
                                          key: 7,
                                          class: "m-assist-note text-caption q-mb-sm",
                                          "data-assist-item": "note",
                                          "data-assist-lesson": row.lessonId
                                        }, _toDisplayString(_ctx.labels.lessonKept) + " " + _toDisplayString(row.anchor) + ": " + _toDisplayString(row.lesson), 9, ["data-assist-lesson"]))
                                      : (row.kind === 'note')
                                        ? (_openBlock(), _createElementBlock("div", {
                                            key: 8,
                                            class: "m-assist-note text-caption q-mb-sm m-assist-pre",
                                            "data-assist-item": "note"
                                          }, _toDisplayString(row.text), 1))
                                        : _createCommentVNode("", true)
                    ], 64))
                  }), 128)),
                  (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.loose, (card) => {
                    return (_openBlock(), _createBlock(_component_m_assist_card, {
                      key: 'a' + card.approvalId,
                      kind: "approval",
                      card: card
                    }, null, 8, ["card"]))
                  }), 128))
                ], 512)
              ], 40, ["aria-busy", "onScroll"]))
            }
        } },
        "m-avatar": { hash: "71857812", make: function (Vue) {
            const { openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, toDisplayString: _toDisplayString, resolveComponent: _resolveComponent, createBlock: _createBlock, normalizeClass: _normalizeClass, createTextVNode: _createTextVNode, withCtx: _withCtx } = Vue

            return function render(_ctx, _cache) {
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_avatar = _resolveComponent("q-avatar")

              return (_openBlock(), _createBlock(_component_q_avatar, {
                class: "m-avatar",
                size: _ctx.size,
                color: _ctx.background,
                "text-color": _ctx.showImage ? undefined : _ctx.textColor,
                square: _ctx.square,
                rounded: _ctx.rounded,
                "aria-label": _ctx.name || undefined
              }, {
                default: _withCtx(() => [
                  (_ctx.showImage)
                    ? (_openBlock(), _createElementBlock("img", {
                        key: 0,
                        src: _ctx.resolvedImage,
                        alt: _ctx.name || '',
                        onError: $event => (_ctx.failedImage = _ctx.resolvedImage)
                      }, null, 40, ["src", "alt", "onError"]))
                    : (_ctx.initials)
                      ? (_openBlock(), _createElementBlock("span", {
                          key: 1,
                          class: "m-avatar-initials"
                        }, _toDisplayString(_ctx.initials), 1))
                      : (_openBlock(), _createBlock(_component_q_icon, {
                          key: 2,
                          name: "sym_o_person"
                        })),
                  (_ctx.shownPresence)
                    ? (_openBlock(), _createElementBlock("span", {
                        key: 3,
                        class: _normalizeClass(["m-avatar-presence", 'm-presence-' + _ctx.shownPresence]),
                        title: _ctx.shownPresence
                      }, null, 10, ["title"]))
                    : _createCommentVNode("", true),
                  (_ctx.tooltip && _ctx.name)
                    ? (_openBlock(), _createBlock(_component_q_tooltip, { key: 4 }, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.name), 1)
                        ]),
                        _: 1
                      }))
                    : _createCommentVNode("", true)
                ]),
                _: 1
              }, 8, ["size", "color", "text-color", "square", "rounded", "aria-label"]))
            }
        } },
        "m-box-body": { hash: "4645e5c2", make: function (Vue) {
            const { renderSlot: _renderSlot, normalizeStyle: _normalizeStyle, openBlock: _openBlock, createElementBlock: _createElementBlock } = Vue

            return function render(_ctx, _cache) {
              return (_openBlock(), _createElementBlock("div", {
                class: "q-pa-xs",
                style: _normalizeStyle(_ctx.bodyStyle)
              }, [
                _renderSlot(_ctx.$slots, "default")
              ], 4))
            }
        } },
        "m-chart": { hash: "e1d8e95a", make: function (Vue) {
            const { createElementVNode: _createElementVNode, normalizeStyle: _normalizeStyle, openBlock: _openBlock, createElementBlock: _createElementBlock } = Vue

            return function render(_ctx, _cache) {
              return (_openBlock(), _createElementBlock("div", {
                class: "chart-container",
                style: _normalizeStyle([{"position":"relative"}, {height:_ctx.height,width:_ctx.width}])
              }, [
                _createElementVNode("canvas", { ref: "canvas" }, null, 512)
              ], 4))
            }
        } },
        "m-chat-assist-card": { hash: "8cfeaaa9", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, createTextVNode: _createTextVNode, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, renderList: _renderList, Fragment: _Fragment, resolveComponent: _resolveComponent, createBlock: _createBlock, createVNode: _createVNode, normalizeClass: _normalizeClass } = Vue

            return function render(_ctx, _cache) {
              const _component_q_input = _resolveComponent("q-input")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_toggle = _resolveComponent("q-toggle")
              const _component_q_select = _resolveComponent("q-select")

              return (_ctx.card && _ctx.card.kind !== 'reply')
                ? (_openBlock(), _createElementBlock("div", {
                    key: 0,
                    class: _normalizeClass(["m-assist-card", 'm-assist-' + _ctx.card.kind + ' m-assist-state-' + _ctx.card.state])
                  }, [
                    _createElementVNode("div", { class: "m-assist-card-title text-weight-medium" }, [
                      _createTextVNode(_toDisplayString(_ctx.card.title) + " ", 1),
                      _createElementVNode("span", { class: "m-assist-card-state text-caption" }, _toDisplayString(_ctx.card.stateLabel), 1)
                    ]),
                    (_ctx.card.summary)
                      ? (_openBlock(), _createElementBlock("div", {
                          key: 0,
                          class: "m-assist-card-summary"
                        }, _toDisplayString(_ctx.card.summary), 1))
                      : _createCommentVNode("", true),
                    (_ctx.card.rows.length)
                      ? (_openBlock(), _createElementBlock("table", {
                          key: 1,
                          class: "m-assist-card-rows"
                        }, [
                          (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.card.rows, (row) => {
                            return (_openBlock(), _createElementBlock("tr", {
                              key: row.label
                            }, [
                              _createElementVNode("th", null, _toDisplayString(row.label), 1),
                              _createElementVNode("td", { class: "m-assist-current" }, _toDisplayString(row.current), 1),
                              _createElementVNode("td", null, "→"),
                              _createElementVNode("td", { class: "m-assist-proposed" }, _toDisplayString(row.proposed), 1)
                            ]))
                          }), 128))
                        ]))
                      : _createCommentVNode("", true),
                    (_ctx.card.askedBy)
                      ? (_openBlock(), _createElementBlock("div", {
                          key: 2,
                          class: "m-assist-card-asked text-caption"
                        }, _toDisplayString(_ctx.card.askedBy), 1))
                      : _createCommentVNode("", true),
                    (_ctx.card.moderatorsDecide)
                      ? (_openBlock(), _createElementBlock("div", {
                          key: 3,
                          class: "m-assist-card-waiting text-caption"
                        }, _toDisplayString(_ctx.card.moderatorsDecide), 1))
                      : _createCommentVNode("", true),
                    (_ctx.card.canDecide)
                      ? (_openBlock(), _createElementBlock("div", {
                          key: 4,
                          class: "m-assist-card-actions"
                        }, [
                          (_ctx.rejecting)
                            ? (_openBlock(), _createBlock(_component_q_input, {
                                key: 0,
                                modelValue: _ctx.feedback,
                                "onUpdate:modelValue": $event => ((_ctx.feedback) = $event),
                                dense: "",
                                outlined: "",
                                autogrow: "",
                                label: _ctx.labels.assistFeedback,
                                class: "m-assist-feedback"
                              }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]))
                            : _createCommentVNode("", true),
                          _createVNode(_component_q_btn, {
                            unelevated: "",
                            "no-caps": "",
                            dense: "",
                            color: "primary",
                            label: _ctx.labels.assistApprove,
                            loading: _ctx.busy,
                            class: "m-assist-approve",
                            onClick: _ctx.approve
                          }, null, 8, ["label", "loading", "onClick"]),
                          _createVNode(_component_q_btn, {
                            flat: "",
                            "no-caps": "",
                            dense: "",
                            label: _ctx.labels.assistReject,
                            disable: _ctx.busy,
                            class: "m-assist-reject",
                            onClick: _ctx.reject
                          }, null, 8, ["label", "disable", "onClick"])
                        ]))
                      : _createCommentVNode("", true),
                    (_ctx.card.canAnswer)
                      ? (_openBlock(), _createElementBlock("div", {
                          key: 5,
                          class: "m-assist-card-actions"
                        }, [
                          (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.card.options, (option) => {
                            return (_openBlock(), _createBlock(_component_q_btn, {
                              key: option,
                              outline: "",
                              "no-caps": "",
                              dense: "",
                              label: option,
                              disable: _ctx.busy,
                              class: "m-assist-option",
                              onClick: $event => (_ctx.answer(option))
                            }, null, 8, ["label", "disable", "onClick"]))
                          }), 128))
                        ]))
                      : _createCommentVNode("", true),
                    (_ctx.card.canAnswerForm)
                      ? (_openBlock(), _createElementBlock("div", {
                          key: 6,
                          class: "m-assist-card-form q-gutter-y-xs"
                        }, [
                          (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.card.fields, (field) => {
                            return (_openBlock(), _createElementBlock(_Fragment, {
                              key: field.name
                            }, [
                              (field.type === 'boolean')
                                ? (_openBlock(), _createBlock(_component_q_toggle, {
                                    key: 0,
                                    modelValue: _ctx.values[field.name],
                                    "onUpdate:modelValue": $event => ((_ctx.values[field.name]) = $event),
                                    dense: "",
                                    label: field.label,
                                    "data-assist-field": field.name
                                  }, null, 8, ["modelValue", "onUpdate:modelValue", "label", "data-assist-field"]))
                                : (field.type === 'choice')
                                  ? (_openBlock(), _createBlock(_component_q_select, {
                                      key: 1,
                                      modelValue: _ctx.values[field.name],
                                      "onUpdate:modelValue": $event => ((_ctx.values[field.name]) = $event),
                                      options: field.options,
                                      dense: "",
                                      outlined: "",
                                      label: field.label + (field.required ? ' *' : ''),
                                      "data-assist-field": field.name
                                    }, null, 8, ["modelValue", "onUpdate:modelValue", "options", "label", "data-assist-field"]))
                                  : (_openBlock(), _createBlock(_component_q_input, {
                                      key: 2,
                                      modelValue: _ctx.values[field.name],
                                      "onUpdate:modelValue": $event => ((_ctx.values[field.name]) = $event),
                                      dense: "",
                                      outlined: "",
                                      type: _ctx.inputType(field),
                                      autogrow: field.type === 'textarea',
                                      label: field.label + (field.required ? ' *' : ''),
                                      "data-assist-field": field.name
                                    }, null, 8, ["modelValue", "onUpdate:modelValue", "type", "autogrow", "label", "data-assist-field"]))
                            ], 64))
                          }), 128)),
                          _createVNode(_component_q_btn, {
                            unelevated: "",
                            "no-caps": "",
                            dense: "",
                            color: "primary",
                            label: _ctx.labels.assistSendAnswer,
                            loading: _ctx.busy,
                            class: "m-assist-send-answer",
                            onClick: _ctx.answerForm
                          }, null, 8, ["label", "loading", "onClick"])
                        ]))
                      : _createCommentVNode("", true),
                    (_ctx.card.answerInAssist)
                      ? (_openBlock(), _createElementBlock("div", {
                          key: 7,
                          class: "m-assist-card-waiting text-caption"
                        }, [
                          _createTextVNode(_toDisplayString(_ctx.labels.assistAnswerInAssist), 1),
                          (_ctx.card.canViewRun)
                            ? (_openBlock(), _createBlock(_component_q_btn, {
                                key: 0,
                                flat: "",
                                "no-caps": "",
                                dense: "",
                                size: "sm",
                                label: _ctx.labels.assistViewRun,
                                class: "m-assist-view-run q-ml-xs",
                                onClick: _ctx.viewRun
                              }, null, 8, ["label", "onClick"]))
                            : _createCommentVNode("", true)
                        ]))
                      : _createCommentVNode("", true),
                    (_ctx.card.waiting)
                      ? (_openBlock(), _createElementBlock("div", {
                          key: 8,
                          class: "m-assist-card-waiting text-caption"
                        }, _toDisplayString(_ctx.card.waiting), 1))
                      : _createCommentVNode("", true),
                    (_ctx.card.decided)
                      ? (_openBlock(), _createElementBlock("div", {
                          key: 9,
                          class: "m-assist-card-decided text-caption"
                        }, _toDisplayString(_ctx.card.decided), 1))
                      : _createCommentVNode("", true),
                    (_ctx.error)
                      ? (_openBlock(), _createElementBlock("div", {
                          key: 10,
                          class: "m-assist-card-error text-negative text-caption"
                        }, _toDisplayString(_ctx.error), 1))
                      : _createCommentVNode("", true)
                  ], 2))
                : (_ctx.card && (_ctx.card.canViewRun || _ctx.card.pictures))
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 1,
                      class: "m-assist-card-run"
                    }, [
                      (_ctx.card.pictures)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 0,
                            class: "m-assist-card-pictures text-caption"
                          }, _toDisplayString(_ctx.card.pictures), 1))
                        : _createCommentVNode("", true),
                      (_ctx.card.canViewRun)
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 1,
                            flat: "",
                            "no-caps": "",
                            dense: "",
                            size: "sm",
                            label: _ctx.labels.assistViewRun,
                            class: "m-assist-view-run",
                            onClick: _ctx.viewRun
                          }, null, 8, ["label", "onClick"]))
                        : _createCommentVNode("", true)
                    ]))
                  : _createCommentVNode("", true)
            }
        } },
        "m-chat-device-setup": { hash: "73e6a134", make: function (Vue) {
            const { resolveComponent: _resolveComponent, createVNode: _createVNode, toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, withCtx: _withCtx, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, withModifiers: _withModifiers, withKeys: _withKeys, renderList: _renderList, Fragment: _Fragment, createTextVNode: _createTextVNode, createBlock: _createBlock, normalizeStyle: _normalizeStyle } = Vue

            return function render(_ctx, _cache) {
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_card_section = _resolveComponent("q-card-section")
              const _component_q_input = _resolveComponent("q-input")
              const _component_q_item_label = _resolveComponent("q-item-label")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_list = _resolveComponent("q-list")
              const _component_m_chat_verification = _resolveComponent("m-chat-verification")
              const _component_q_card_actions = _resolveComponent("q-card-actions")
              const _component_q_card = _resolveComponent("q-card")
              const _component_q_dialog = _resolveComponent("q-dialog")

              return (_openBlock(), _createBlock(_component_q_dialog, {
                "model-value": _ctx.modelValue,
                maximized: _ctx.phone,
                "onUpdate:modelValue": _ctx.setOpen
              }, {
                default: _withCtx(() => [
                  _createVNode(_component_q_card, {
                    class: "m-chat-device-setup column no-wrap",
                    style: _normalizeStyle(_ctx.phone ? '' : 'width:480px;max-width:95vw')
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_card_section, { class: "row items-center no-wrap q-pb-none" }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_icon, {
                            name: "sym_o_phonelink_lock",
                            size: "24px",
                            class: "text-primary q-mr-sm"
                          }),
                          _createElementVNode("div", { class: "text-h6 col" }, _toDisplayString(_ctx.t('Set up this device')), 1),
                          _createVNode(_component_q_btn, {
                            flat: "",
                            round: "",
                            dense: "",
                            icon: "sym_o_close",
                            "aria-label": _ctx.t('Close'),
                            onClick: _ctx.close
                          }, null, 8, ["aria-label", "onClick"])
                        ]),
                        _: 1
                      }),
                      _createVNode(_component_q_card_section, {
                        class: "col scroll",
                        style: {"min-height":"0"}
                      }, {
                        default: _withCtx(() => [
                          (_ctx.done)
                            ? (_openBlock(), _createElementBlock("div", {
                                key: 0,
                                class: "text-positive m-chat-device-setup-done",
                                role: "status"
                              }, _toDisplayString(_ctx.t('This device is set up: it reads your encrypted messages.')), 1))
                            : (_openBlock(), _createElementBlock(_Fragment, { key: 1 }, [
                                _createElementVNode("div", { class: "text-body2 q-mb-md" }, _toDisplayString(_ctx.t('Messages sent before this device was added were encrypted for your other devices. To read them here, use one of these.')), 1),
                                (_ctx.hasBackup)
                                  ? (_openBlock(), _createElementBlock("div", {
                                      key: 0,
                                      class: "q-mb-md m-chat-device-setup-key"
                                    }, [
                                      _createElementVNode("div", { class: "text-subtitle2" }, _toDisplayString(_ctx.t('Your recovery key')), 1),
                                      _createElementVNode("div", { class: "text-caption m-muted q-mb-xs" }, _toDisplayString(_ctx.t('The key you kept when you set up key backup.')), 1),
                                      _createElementVNode("div", { class: "row no-wrap items-center q-gutter-sm" }, [
                                        _createElementVNode("div", {
                                          class: "col",
                                          style: {"min-width":"0"}
                                        }, [
                                          _createVNode(_component_q_input, {
                                            modelValue: _ctx.recoveryKey,
                                            "onUpdate:modelValue": $event => ((_ctx.recoveryKey) = $event),
                                            dense: "",
                                            outlined: "",
                                            autocomplete: "off",
                                            spellcheck: "false",
                                            name: "setupRecoveryKey",
                                            label: _ctx.t('Recovery key'),
                                            onKeydown: _withKeys(_withModifiers(_ctx.restore, ["prevent"]), ["enter"])
                                          }, null, 8, ["modelValue", "onUpdate:modelValue", "label", "onKeydown"])
                                        ]),
                                        _createVNode(_component_q_btn, {
                                          unelevated: "",
                                          "no-caps": "",
                                          color: "primary",
                                          label: _ctx.t('Restore'),
                                          loading: _ctx.busy,
                                          disable: !_ctx.recoveryKey.trim(),
                                          class: "m-chat-device-setup-restore",
                                          onClick: _ctx.restore
                                        }, null, 8, ["label", "loading", "disable", "onClick"])
                                      ])
                                    ]))
                                  : _createCommentVNode("", true),
                                (_ctx.devices.length)
                                  ? (_openBlock(), _createElementBlock("div", {
                                      key: 1,
                                      class: "m-chat-device-setup-devices"
                                    }, [
                                      _createElementVNode("div", { class: "text-subtitle2" }, _toDisplayString(_ctx.t('Another of your devices')), 1),
                                      _createElementVNode("div", { class: "text-caption m-muted q-mb-xs" }, _toDisplayString(_ctx.t('Verify this device from one you use, with Chat or My devices open there: you compare emoji on both.')), 1),
                                      _createVNode(_component_q_list, {
                                        dense: "",
                                        separator: "",
                                        bordered: "",
                                        class: "rounded-borders"
                                      }, {
                                        default: _withCtx(() => [
                                          (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.devices, (d) => {
                                            return (_openBlock(), _createBlock(_component_q_item, {
                                              key: d.deviceId,
                                              class: "m-chat-device-setup-device",
                                              "data-device": d.deviceId
                                            }, {
                                              default: _withCtx(() => [
                                                _createVNode(_component_q_item_section, { style: {"min-width":"0"} }, {
                                                  default: _withCtx(() => [
                                                    _createVNode(_component_q_item_label, { class: "ellipsis" }, {
                                                      default: _withCtx(() => [
                                                        _createTextVNode(_toDisplayString(_ctx.nameOf(d)), 1)
                                                      ]),
                                                      _: 2
                                                    }, 1024),
                                                    (d.lastSeenDate)
                                                      ? (_openBlock(), _createBlock(_component_q_item_label, {
                                                          key: 0,
                                                          caption: ""
                                                        }, {
                                                          default: _withCtx(() => [
                                                            _createTextVNode(_toDisplayString(_ctx.t('last seen')) + " " + _toDisplayString(_ctx.whenText(d.lastSeenDate)), 1)
                                                          ]),
                                                          _: 2
                                                        }, 1024))
                                                      : _createCommentVNode("", true)
                                                  ]),
                                                  _: 2
                                                }, 1024),
                                                _createVNode(_component_q_item_section, { side: "" }, {
                                                  default: _withCtx(() => [
                                                    _createVNode(_component_q_btn, {
                                                      flat: "",
                                                      dense: "",
                                                      "no-caps": "",
                                                      color: "primary",
                                                      icon: "sym_o_verified_user",
                                                      label: _ctx.t('Verify'),
                                                      class: "m-chat-device-setup-verify",
                                                      onClick: $event => (_ctx.verify(d))
                                                    }, null, 8, ["label", "onClick"])
                                                  ]),
                                                  _: 2
                                                }, 1024)
                                              ]),
                                              _: 2
                                            }, 1032, ["data-device"]))
                                          }), 128))
                                        ]),
                                        _: 1
                                      })
                                    ]))
                                  : _createCommentVNode("", true),
                                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.flows, (v) => {
                                  return (_openBlock(), _createBlock(_component_m_chat_verification, {
                                    key: v.flowId,
                                    flow: v,
                                    who: _ctx.whoOf(v),
                                    "can-retry": _ctx.canRetry(v),
                                    class: "q-mt-md",
                                    onRetry: $event => (_ctx.retry(v))
                                  }, null, 8, ["flow", "who", "can-retry", "onRetry"]))
                                }), 128)),
                                (_ctx.waiting && !_ctx.waitedLong)
                                  ? (_openBlock(), _createElementBlock("div", {
                                      key: 2,
                                      class: "m-muted q-mt-sm m-chat-device-setup-waiting",
                                      role: "status"
                                    }, _toDisplayString(_ctx.t('Verified. Getting your keys from the other device…')), 1))
                                  : _createCommentVNode("", true),
                                (_ctx.waitedLong)
                                  ? (_openBlock(), _createElementBlock("div", {
                                      key: 3,
                                      class: "q-mt-sm m-chat-device-setup-slow",
                                      role: "status"
                                    }, [
                                      _createElementVNode("div", { class: "text-negative" }, _toDisplayString(_ctx.t('Your other device did not send the keys. Open Chat there and keep it open, then try again, or use your recovery key.')), 1),
                                      _createElementVNode("div", { class: "row q-gutter-xs q-mt-xs" }, [
                                        _createVNode(_component_q_btn, {
                                          unelevated: "",
                                          "no-caps": "",
                                          color: "primary",
                                          label: _ctx.t('Try again'),
                                          class: "m-chat-device-setup-again",
                                          onClick: _ctx.askAgain
                                        }, null, 8, ["label", "onClick"]),
                                        (_ctx.hasBackup)
                                          ? (_openBlock(), _createBlock(_component_q_btn, {
                                              key: 0,
                                              flat: "",
                                              "no-caps": "",
                                              color: "primary",
                                              label: _ctx.t('Use your recovery key'),
                                              class: "m-chat-device-setup-use-key",
                                              onClick: _ctx.useRecoveryKey
                                            }, null, 8, ["label", "onClick"]))
                                          : _createCommentVNode("", true)
                                      ])
                                    ]))
                                  : _createCommentVNode("", true)
                              ], 64))
                        ]),
                        _: 1
                      }),
                      _createVNode(_component_q_card_actions, { align: "right" }, {
                        default: _withCtx(() => [
                          (!_ctx.done)
                            ? (_openBlock(), _createBlock(_component_q_btn, {
                                key: 0,
                                flat: "",
                                "no-caps": "",
                                label: _ctx.t('Not now'),
                                class: "m-chat-device-setup-later",
                                onClick: _ctx.later
                              }, null, 8, ["label", "onClick"]))
                            : (_openBlock(), _createBlock(_component_q_btn, {
                                key: 1,
                                unelevated: "",
                                "no-caps": "",
                                color: "primary",
                                label: _ctx.t('Done'),
                                onClick: _ctx.close
                              }, null, 8, ["label", "onClick"]))
                        ]),
                        _: 1
                      })
                    ]),
                    _: 1
                  }, 8, ["style"])
                ]),
                _: 1
              }, 8, ["model-value", "maximized", "onUpdate:modelValue"]))
            }
        } },
        "m-chat-invites": { hash: "86ac85fd", make: function (Vue) {
            const { resolveComponent: _resolveComponent, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, createElementBlock: _createElementBlock, toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, createVNode: _createVNode, renderList: _renderList, Fragment: _Fragment, createTextVNode: _createTextVNode, withCtx: _withCtx } = Vue

            return function render(_ctx, _cache) {
              const _component_q_linear_progress = _resolveComponent("q-linear-progress")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_chip = _resolveComponent("q-chip")
              const _component_q_item_label = _resolveComponent("q-item-label")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_input = _resolveComponent("q-input")
              const _component_q_select = _resolveComponent("q-select")
              const _component_q_toggle = _resolveComponent("q-toggle")
              const _component_q_separator = _resolveComponent("q-separator")
              const _component_m_dialog = _resolveComponent("m-dialog")

              return (_openBlock(), _createBlock(_component_m_dialog, {
                "model-value": _ctx.modelValue,
                "onUpdate:modelValue": $event => (_ctx.$emit('update:modelValue', $event)),
                title: _ctx.t('Invite links'),
                width: "560",
                class: "m-chat-invites"
              }, {
                default: _withCtx(() => [
                  (_ctx.loading)
                    ? (_openBlock(), _createBlock(_component_q_linear_progress, {
                        key: 0,
                        indeterminate: "",
                        color: "primary"
                      }))
                    : _createCommentVNode("", true),
                  (_ctx.qr)
                    ? (_openBlock(), _createElementBlock("div", {
                        key: 1,
                        class: "column items-center q-gutter-y-sm m-chat-invite-qr"
                      }, [
                        (_ctx.qr.svg)
                          ? (_openBlock(), _createElementBlock("img", {
                              key: 0,
                              src: _ctx.qrSrc(),
                              alt: _ctx.t('QR code of the invite link'),
                              style: {"width":"240px","height":"240px","background":"#fff","padding":"8px"}
                            }, null, 8, ["src", "alt"]))
                          : (!_ctx.qr.loading)
                            ? (_openBlock(), _createElementBlock("div", {
                                key: 1,
                                class: "m-muted"
                              }, _toDisplayString(_ctx.t('No QR code')), 1))
                            : _createCommentVNode("", true),
                        _createElementVNode("div", {
                          class: "text-caption",
                          style: {"word-break":"break-all"}
                        }, _toDisplayString(_ctx.qr.url), 1),
                        _createElementVNode("div", { class: "row q-gutter-x-sm" }, [
                          _createVNode(_component_q_btn, {
                            flat: "",
                            "no-caps": "",
                            icon: "sym_o_content_copy",
                            label: _ctx.t('Copy'),
                            onClick: $event => (_ctx.copy(_ctx.qr.link))
                          }, null, 8, ["label", "onClick"]),
                          (_ctx.qr.svg)
                            ? (_openBlock(), _createBlock(_component_q_btn, {
                                key: 0,
                                flat: "",
                                "no-caps": "",
                                icon: "sym_o_download",
                                label: _ctx.t('Download'),
                                href: _ctx.qrSrc(),
                                download: "invite-qr.svg"
                              }, null, 8, ["label", "href"]))
                            : _createCommentVNode("", true),
                          _createVNode(_component_q_btn, {
                            flat: "",
                            "no-caps": "",
                            icon: "sym_o_arrow_back",
                            label: _ctx.t('Back'),
                            onClick: $event => (_ctx.qr = null)
                          }, null, 8, ["label", "onClick"])
                        ])
                      ]))
                    : (_openBlock(), _createElementBlock(_Fragment, { key: 2 }, [
                        _createVNode(_component_q_list, {
                          dense: "",
                          separator: ""
                        }, {
                          default: _withCtx(() => [
                            (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.links, (link) => {
                              return (_openBlock(), _createBlock(_component_q_item, {
                                key: link.chatInviteLinkId,
                                class: "q-px-xs m-chat-invite-link",
                                "data-link": link.chatInviteLinkId
                              }, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_item_section, null, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_item_label, { class: "text-weight-medium" }, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(link.label || _ctx.t('Invite link')), 1),
                                          (link.approvalRequired)
                                            ? (_openBlock(), _createBlock(_component_q_chip, {
                                                key: 0,
                                                dense: "",
                                                square: "",
                                                class: "m-tonal q-ml-xs"
                                              }, {
                                                default: _withCtx(() => [
                                                  _createTextVNode(_toDisplayString(_ctx.t('Approval')), 1)
                                                ]),
                                                _: 1
                                              }))
                                            : _createCommentVNode("", true)
                                        ]),
                                        _: 2
                                      }, 1024),
                                      _createVNode(_component_q_item_label, { caption: "" }, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(_ctx.expiryText(link)) + " · " + _toDisplayString(_ctx.usesText(link)), 1),
                                          (link.createdByName)
                                            ? (_openBlock(), _createElementBlock("span", { key: 0 }, " · " + _toDisplayString(link.createdByName), 1))
                                            : _createCommentVNode("", true)
                                        ]),
                                        _: 2
                                      }, 1024)
                                    ]),
                                    _: 2
                                  }, 1024),
                                  _createVNode(_component_q_item_section, { side: "" }, {
                                    default: _withCtx(() => [
                                      _createElementVNode("div", { class: "row no-wrap" }, [
                                        _createVNode(_component_q_btn, {
                                          flat: "",
                                          round: "",
                                          dense: "",
                                          icon: "sym_o_content_copy",
                                          "aria-label": _ctx.t('Copy'),
                                          onClick: $event => (_ctx.copy(link))
                                        }, null, 8, ["aria-label", "onClick"]),
                                        _createVNode(_component_q_btn, {
                                          flat: "",
                                          round: "",
                                          dense: "",
                                          icon: "sym_o_qr_code_2",
                                          "aria-label": _ctx.t('QR code'),
                                          onClick: $event => (_ctx.showQr(link))
                                        }, null, 8, ["aria-label", "onClick"]),
                                        (_ctx.canShare)
                                          ? (_openBlock(), _createBlock(_component_q_btn, {
                                              key: 0,
                                              flat: "",
                                              round: "",
                                              dense: "",
                                              icon: "sym_o_share",
                                              "aria-label": _ctx.t('Share'),
                                              onClick: $event => (_ctx.share(link))
                                            }, null, 8, ["aria-label", "onClick"]))
                                          : _createCommentVNode("", true),
                                        _createVNode(_component_q_btn, {
                                          flat: "",
                                          round: "",
                                          dense: "",
                                          icon: "sym_o_link_off",
                                          color: "negative",
                                          "aria-label": _ctx.t('Revoke'),
                                          onClick: $event => (_ctx.revoke(link))
                                        }, null, 8, ["aria-label", "onClick"])
                                      ])
                                    ]),
                                    _: 2
                                  }, 1024)
                                ]),
                                _: 2
                              }, 1032, ["data-link"]))
                            }), 128)),
                            (!_ctx.loading && !_ctx.links.length)
                              ? (_openBlock(), _createBlock(_component_q_item, { key: 0 }, {
                                  default: _withCtx(() => [
                                    _createVNode(_component_q_item_section, { class: "m-muted" }, {
                                      default: _withCtx(() => [
                                        _createTextVNode(_toDisplayString(_ctx.t('No invite links')), 1)
                                      ]),
                                      _: 1
                                    })
                                  ]),
                                  _: 1
                                }))
                              : _createCommentVNode("", true)
                          ]),
                          _: 1
                        }),
                        (_ctx.canMake)
                          ? (_openBlock(), _createElementBlock(_Fragment, { key: 0 }, [
                              _createElementVNode("div", { class: "text-subtitle2 q-mt-md" }, _toDisplayString(_ctx.t('New link')), 1),
                              _createElementVNode("div", { class: "row q-col-gutter-sm items-end" }, [
                                _createElementVNode("div", { class: "col-12 col-sm-6" }, [
                                  _createVNode(_component_q_input, {
                                    modelValue: _ctx.form.label,
                                    "onUpdate:modelValue": $event => ((_ctx.form.label) = $event),
                                    dense: "",
                                    outlined: "",
                                    "stack-label": "",
                                    maxlength: "100",
                                    label: _ctx.t('Label (optional)'),
                                    name: "inviteLabel"
                                  }, null, 8, ["modelValue", "onUpdate:modelValue", "label"])
                                ]),
                                _createElementVNode("div", { class: "col-6 col-sm-3" }, [
                                  _createVNode(_component_q_select, {
                                    modelValue: _ctx.form.expiryHours,
                                    "onUpdate:modelValue": $event => ((_ctx.form.expiryHours) = $event),
                                    options: _ctx.expiryOptions,
                                    "emit-value": "",
                                    "map-options": "",
                                    dense: "",
                                    outlined: "",
                                    "stack-label": "",
                                    label: _ctx.t('Ends'),
                                    name: "inviteExpiry"
                                  }, null, 8, ["modelValue", "onUpdate:modelValue", "options", "label"])
                                ]),
                                _createElementVNode("div", { class: "col-6 col-sm-3" }, [
                                  _createVNode(_component_q_select, {
                                    modelValue: _ctx.form.maxUses,
                                    "onUpdate:modelValue": $event => ((_ctx.form.maxUses) = $event),
                                    options: _ctx.useOptions,
                                    "emit-value": "",
                                    "map-options": "",
                                    dense: "",
                                    outlined: "",
                                    "stack-label": "",
                                    label: _ctx.t('Takes'),
                                    name: "inviteUses"
                                  }, null, 8, ["modelValue", "onUpdate:modelValue", "options", "label"])
                                ])
                              ]),
                              (_ctx.roomKind === 'private')
                                ? (_openBlock(), _createBlock(_component_q_toggle, {
                                    key: 0,
                                    modelValue: _ctx.form.approvalRequired,
                                    "onUpdate:modelValue": $event => ((_ctx.form.approvalRequired) = $event),
                                    label: _ctx.t('A moderator approves each person'),
                                    class: "q-mt-xs"
                                  }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]))
                                : _createCommentVNode("", true),
                              _createElementVNode("div", { class: "text-caption m-muted q-mt-xs" }, _toDisplayString(_ctx.roomKind === 'public' ? _ctx.t('Anyone with an account here may join a public room: the link is a shortcut.') : _ctx.t('People need an account on this server to join.')), 1),
                              _createElementVNode("div", { class: "row justify-end q-mt-sm" }, [
                                _createVNode(_component_q_btn, {
                                  unelevated: "",
                                  "no-caps": "",
                                  color: "primary",
                                  icon: "sym_o_add_link",
                                  label: _ctx.t('Make a link'),
                                  loading: _ctx.making,
                                  class: "m-chat-invite-make",
                                  onClick: _ctx.make
                                }, null, 8, ["label", "loading", "onClick"])
                              ])
                            ], 64))
                          : _createCommentVNode("", true),
                        (_ctx.canList)
                          ? (_openBlock(), _createElementBlock(_Fragment, { key: 1 }, [
                              _createVNode(_component_q_separator, { class: "q-my-md" }),
                              _createVNode(_component_q_toggle, {
                                "model-value": _ctx.listed,
                                "onUpdate:modelValue": _ctx.setListed,
                                label: _ctx.t('List in Browse: people can ask to join'),
                                class: "m-chat-listed"
                              }, null, 8, ["model-value", "onUpdate:modelValue", "label"])
                            ], 64))
                          : _createCommentVNode("", true)
                      ], 64))
                ]),
                _: 1
              }, 8, ["model-value", "onUpdate:modelValue", "title"]))
            }
        } },
        "m-chat-join-requests": { hash: "7caf6953", make: function (Vue) {
            const { resolveComponent: _resolveComponent, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, renderList: _renderList, Fragment: _Fragment, createElementBlock: _createElementBlock, createVNode: _createVNode, withCtx: _withCtx, toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, createElementVNode: _createElementVNode } = Vue

            return function render(_ctx, _cache) {
              const _component_q_linear_progress = _resolveComponent("q-linear-progress")
              const _component_m_avatar = _resolveComponent("m-avatar")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item_label = _resolveComponent("q-item-label")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_list = _resolveComponent("q-list")
              const _component_m_dialog = _resolveComponent("m-dialog")

              return (_openBlock(), _createBlock(_component_m_dialog, {
                "model-value": _ctx.modelValue,
                "onUpdate:modelValue": $event => (_ctx.$emit('update:modelValue', $event)),
                title: _ctx.t('Join requests'),
                width: "560",
                class: "m-chat-join-requests"
              }, {
                default: _withCtx(() => [
                  (_ctx.loading)
                    ? (_openBlock(), _createBlock(_component_q_linear_progress, {
                        key: 0,
                        indeterminate: "",
                        color: "primary"
                      }))
                    : _createCommentVNode("", true),
                  _createVNode(_component_q_list, {
                    dense: "",
                    separator: ""
                  }, {
                    default: _withCtx(() => [
                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.requests, (request) => {
                        return (_openBlock(), _createBlock(_component_q_item, {
                          key: request.chatJoinRequestId,
                          class: "q-px-xs m-chat-join-request",
                          "data-user": request.userId
                        }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_item_section, { avatar: "" }, {
                              default: _withCtx(() => [
                                _createVNode(_component_m_avatar, {
                                  name: request.name,
                                  "user-id": request.userId,
                                  size: "32px"
                                }, null, 8, ["name", "user-id"])
                              ]),
                              _: 2
                            }, 1024),
                            _createVNode(_component_q_item_section, null, {
                              default: _withCtx(() => [
                                _createVNode(_component_q_item_label, { class: "text-weight-medium" }, {
                                  default: _withCtx(() => [
                                    _createTextVNode(_toDisplayString(request.name), 1)
                                  ]),
                                  _: 2
                                }, 1024),
                                (request.note)
                                  ? (_openBlock(), _createBlock(_component_q_item_label, {
                                      key: 0,
                                      class: "ellipsis-2-lines"
                                    }, {
                                      default: _withCtx(() => [
                                        _createTextVNode(_toDisplayString(request.note), 1)
                                      ]),
                                      _: 2
                                    }, 1024))
                                  : _createCommentVNode("", true),
                                _createVNode(_component_q_item_label, { caption: "" }, {
                                  default: _withCtx(() => [
                                    _createTextVNode(_toDisplayString(_ctx.when(request.requestedDate)) + " · " + _toDisplayString(_ctx.source(request)), 1),
                                    (request.wasRemoved)
                                      ? (_openBlock(), _createElementBlock("span", {
                                          key: 0,
                                          class: "text-warning"
                                        }, " · " + _toDisplayString(_ctx.t('Was taken out of this room')), 1))
                                      : _createCommentVNode("", true)
                                  ]),
                                  _: 2
                                }, 1024)
                              ]),
                              _: 2
                            }, 1024),
                            _createVNode(_component_q_item_section, { side: "" }, {
                              default: _withCtx(() => [
                                _createElementVNode("div", { class: "row no-wrap q-gutter-x-xs" }, [
                                  _createVNode(_component_q_btn, {
                                    flat: "",
                                    dense: "",
                                    "no-caps": "",
                                    color: "negative",
                                    label: _ctx.t('Deny'),
                                    disable: _ctx.busy,
                                    onClick: $event => (_ctx.decide([request], 'deny'))
                                  }, null, 8, ["label", "disable", "onClick"]),
                                  _createVNode(_component_q_btn, {
                                    unelevated: "",
                                    dense: "",
                                    "no-caps": "",
                                    color: "primary",
                                    label: _ctx.t('Approve'),
                                    disable: _ctx.busy,
                                    class: "m-chat-join-approve",
                                    onClick: $event => (_ctx.decide([request], 'approve'))
                                  }, null, 8, ["label", "disable", "onClick"])
                                ])
                              ]),
                              _: 2
                            }, 1024)
                          ]),
                          _: 2
                        }, 1032, ["data-user"]))
                      }), 128)),
                      (!_ctx.loading && !_ctx.requests.length)
                        ? (_openBlock(), _createBlock(_component_q_item, { key: 0 }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_item_section, { class: "m-muted" }, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.t('Nobody is waiting to join')), 1)
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }))
                        : _createCommentVNode("", true)
                    ]),
                    _: 1
                  }),
                  (_ctx.requests.length > 1)
                    ? (_openBlock(), _createElementBlock("div", {
                        key: 1,
                        class: "row justify-end q-mt-sm"
                      }, [
                        _createVNode(_component_q_btn, {
                          flat: "",
                          "no-caps": "",
                          color: "primary",
                          label: _ctx.t('Approve all'),
                          disable: _ctx.busy,
                          onClick: $event => (_ctx.decide(_ctx.requests, 'approve'))
                        }, null, 8, ["label", "disable", "onClick"])
                      ]))
                    : _createCommentVNode("", true)
                ]),
                _: 1
              }, 8, ["model-value", "onUpdate:modelValue", "title"]))
            }
        } },
        "m-chat-networks": { hash: "e4ba9f73", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, createVNode: _createVNode, renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, createElementVNode: _createElementVNode, resolveDirective: _resolveDirective, withDirectives: _withDirectives } = Vue

            return function render(_ctx, _cache) {
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_badge = _resolveComponent("q-badge")
              const _component_q_item_label = _resolveComponent("q-item-label")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_menu = _resolveComponent("q-menu")
              const _component_q_card_section = _resolveComponent("q-card-section")
              const _component_q_card = _resolveComponent("q-card")
              const _component_q_dialog = _resolveComponent("q-dialog")
              const _component_q_btn = _resolveComponent("q-btn")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_ctx.ways.length > 1)
                ? (_openBlock(), _createBlock(_component_q_btn, {
                    key: 0,
                    flat: "",
                    round: "",
                    dense: "",
                    size: "sm",
                    icon: _ctx.icon,
                    class: "m-chat-networks",
                    "aria-label": _ctx.title,
                    onClick: $event => (_ctx.phone ? (_ctx.sheet = true) : null)
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_tooltip, null, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.title), 1)
                        ]),
                        _: 1
                      }),
                      (!_ctx.phone)
                        ? (_openBlock(), _createBlock(_component_q_menu, {
                            key: 0,
                            anchor: "top left",
                            self: "bottom left"
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_list, {
                                class: "m-chat-ways",
                                style: {"min-width":"260px"}
                              }, {
                                default: _withCtx(() => [
                                  (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.ways, (way) => {
                                    return _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                      key: way.key,
                                      clickable: way.usable && !way.current,
                                      disable: !way.usable,
                                      active: way.current,
                                      "data-way": way.network + ':' + way.kind,
                                      onClick: $event => (_ctx.choose(way))
                                    }, {
                                      default: _withCtx(() => [
                                        _createVNode(_component_q_item_section, { avatar: "" }, {
                                          default: _withCtx(() => [
                                            _createVNode(_component_q_icon, {
                                              name: way.icon
                                            }, null, 8, ["name"])
                                          ]),
                                          _: 2
                                        }, 1024),
                                        _createVNode(_component_q_item_section, null, {
                                          default: _withCtx(() => [
                                            _createVNode(_component_q_item_label, null, {
                                              default: _withCtx(() => [
                                                _createTextVNode(_toDisplayString(way.name), 1),
                                                (way.best)
                                                  ? (_openBlock(), _createBlock(_component_q_badge, {
                                                      key: 0,
                                                      color: "primary",
                                                      class: "q-ml-xs m-chat-way-best"
                                                    }, {
                                                      default: _withCtx(() => [
                                                        _createTextVNode(_toDisplayString(_ctx.t('Best')), 1)
                                                      ]),
                                                      _: 1
                                                    }))
                                                  : _createCommentVNode("", true),
                                                (way.current)
                                                  ? (_openBlock(), _createElementBlock("span", {
                                                      key: 1,
                                                      class: "text-caption m-muted q-ml-xs"
                                                    }, _toDisplayString(_ctx.t('Here')), 1))
                                                  : _createCommentVNode("", true)
                                              ]),
                                              _: 2
                                            }, 1024),
                                            (way.detail)
                                              ? (_openBlock(), _createBlock(_component_q_item_label, {
                                                  key: 0,
                                                  caption: "",
                                                  class: "ellipsis"
                                                }, {
                                                  default: _withCtx(() => [
                                                    _createTextVNode(_toDisplayString(way.detail), 1)
                                                  ]),
                                                  _: 2
                                                }, 1024))
                                              : _createCommentVNode("", true),
                                            _createVNode(_component_q_item_label, {
                                              caption: "",
                                              class: "row no-wrap items-center m-chat-way-label"
                                            }, {
                                              default: _withCtx(() => [
                                                (way.label.icon)
                                                  ? (_openBlock(), _createBlock(_component_q_icon, {
                                                      key: 0,
                                                      name: way.label.icon,
                                                      size: "14px",
                                                      class: "q-mr-xs"
                                                    }, null, 8, ["name"]))
                                                  : _createCommentVNode("", true),
                                                _createElementVNode("span", { class: "ellipsis" }, _toDisplayString(way.label.text || way.label.banner), 1)
                                              ]),
                                              _: 2
                                            }, 1024)
                                          ]),
                                          _: 2
                                        }, 1024),
                                        (way.reason)
                                          ? (_openBlock(), _createBlock(_component_q_item_section, {
                                              key: 0,
                                              side: "",
                                              class: "text-caption"
                                            }, {
                                              default: _withCtx(() => [
                                                _createTextVNode(_toDisplayString(way.reason), 1)
                                              ]),
                                              _: 2
                                            }, 1024))
                                          : _createCommentVNode("", true)
                                      ]),
                                      _: 2
                                    }, 1032, ["clickable", "disable", "active", "data-way", "onClick"])), [
                                      [_directive_close_popup, _ctx.closes]
                                    ])
                                  }), 128))
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }))
                        : _createCommentVNode("", true),
                      (_ctx.phone)
                        ? (_openBlock(), _createBlock(_component_q_dialog, {
                            key: 1,
                            modelValue: _ctx.sheet,
                            "onUpdate:modelValue": $event => ((_ctx.sheet) = $event),
                            position: "bottom"
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_card, { class: "full-width" }, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_card_section, { class: "text-subtitle2 q-pb-none" }, {
                                    default: _withCtx(() => [
                                      _createTextVNode(_toDisplayString(_ctx.t('Send with')), 1)
                                    ]),
                                    _: 1
                                  }),
                                  _createVNode(_component_q_list, {
                                    class: "m-chat-ways",
                                    style: {"min-width":"260px"}
                                  }, {
                                    default: _withCtx(() => [
                                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.ways, (way) => {
                                        return _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                          key: way.key,
                                          clickable: way.usable && !way.current,
                                          disable: !way.usable,
                                          active: way.current,
                                          "data-way": way.network + ':' + way.kind,
                                          onClick: $event => (_ctx.choose(way))
                                        }, {
                                          default: _withCtx(() => [
                                            _createVNode(_component_q_item_section, { avatar: "" }, {
                                              default: _withCtx(() => [
                                                _createVNode(_component_q_icon, {
                                                  name: way.icon
                                                }, null, 8, ["name"])
                                              ]),
                                              _: 2
                                            }, 1024),
                                            _createVNode(_component_q_item_section, null, {
                                              default: _withCtx(() => [
                                                _createVNode(_component_q_item_label, null, {
                                                  default: _withCtx(() => [
                                                    _createTextVNode(_toDisplayString(way.name), 1),
                                                    (way.best)
                                                      ? (_openBlock(), _createBlock(_component_q_badge, {
                                                          key: 0,
                                                          color: "primary",
                                                          class: "q-ml-xs m-chat-way-best"
                                                        }, {
                                                          default: _withCtx(() => [
                                                            _createTextVNode(_toDisplayString(_ctx.t('Best')), 1)
                                                          ]),
                                                          _: 1
                                                        }))
                                                      : _createCommentVNode("", true),
                                                    (way.current)
                                                      ? (_openBlock(), _createElementBlock("span", {
                                                          key: 1,
                                                          class: "text-caption m-muted q-ml-xs"
                                                        }, _toDisplayString(_ctx.t('Here')), 1))
                                                      : _createCommentVNode("", true)
                                                  ]),
                                                  _: 2
                                                }, 1024),
                                                (way.detail)
                                                  ? (_openBlock(), _createBlock(_component_q_item_label, {
                                                      key: 0,
                                                      caption: "",
                                                      class: "ellipsis"
                                                    }, {
                                                      default: _withCtx(() => [
                                                        _createTextVNode(_toDisplayString(way.detail), 1)
                                                      ]),
                                                      _: 2
                                                    }, 1024))
                                                  : _createCommentVNode("", true),
                                                _createVNode(_component_q_item_label, {
                                                  caption: "",
                                                  class: "row no-wrap items-center m-chat-way-label"
                                                }, {
                                                  default: _withCtx(() => [
                                                    (way.label.icon)
                                                      ? (_openBlock(), _createBlock(_component_q_icon, {
                                                          key: 0,
                                                          name: way.label.icon,
                                                          size: "14px",
                                                          class: "q-mr-xs"
                                                        }, null, 8, ["name"]))
                                                      : _createCommentVNode("", true),
                                                    _createElementVNode("span", { class: "ellipsis" }, _toDisplayString(way.label.text || way.label.banner), 1)
                                                  ]),
                                                  _: 2
                                                }, 1024)
                                              ]),
                                              _: 2
                                            }, 1024),
                                            (way.reason)
                                              ? (_openBlock(), _createBlock(_component_q_item_section, {
                                                  key: 0,
                                                  side: "",
                                                  class: "text-caption"
                                                }, {
                                                  default: _withCtx(() => [
                                                    _createTextVNode(_toDisplayString(way.reason), 1)
                                                  ]),
                                                  _: 2
                                                }, 1024))
                                              : _createCommentVNode("", true)
                                          ]),
                                          _: 2
                                        }, 1032, ["clickable", "disable", "active", "data-way", "onClick"])), [
                                          [_directive_close_popup, _ctx.closes]
                                        ])
                                      }), 128))
                                    ]),
                                    _: 1
                                  })
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["modelValue", "onUpdate:modelValue"]))
                        : _createCommentVNode("", true)
                    ]),
                    _: 1
                  }, 8, ["icon", "aria-label", "onClick"]))
                : _createCommentVNode("", true)
            }
        } },
        "m-chat-person": { hash: "6187cdd3", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, createVNode: _createVNode, resolveDirective: _resolveDirective, createBlock: _createBlock, withDirectives: _withDirectives, withKeys: _withKeys, renderList: _renderList, Fragment: _Fragment, normalizeStyle: _normalizeStyle } = Vue

            return function render(_ctx, _cache) {
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_menu = _resolveComponent("q-menu")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_card_section = _resolveComponent("q-card-section")
              const _component_q_input = _resolveComponent("q-input")
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_badge = _resolveComponent("q-badge")
              const _component_q_item_label = _resolveComponent("q-item-label")
              const _component_q_separator = _resolveComponent("q-separator")
              const _component_q_card_actions = _resolveComponent("q-card-actions")
              const _component_q_card = _resolveComponent("q-card")
              const _component_q_dialog = _resolveComponent("q-dialog")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_ctx.person)
                ? (_openBlock(), _createBlock(_component_q_card, {
                    key: 0,
                    flat: "",
                    bordered: "",
                    class: "m-chat-person q-ma-sm"
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_card_section, { class: "row items-center no-wrap q-py-sm" }, {
                        default: _withCtx(() => [
                          _createElementVNode("div", {
                            class: "col",
                            style: {"min-width":"0"}
                          }, [
                            _createElementVNode("div", { class: "text-subtitle2 ellipsis m-chat-person-name" }, _toDisplayString(_ctx.title), 1),
                            (_ctx.username)
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 0,
                                  class: "text-caption m-muted ellipsis"
                                }, _toDisplayString(_ctx.username), 1))
                              : _createCommentVNode("", true)
                          ]),
                          _createVNode(_component_q_btn, {
                            flat: "",
                            round: "",
                            dense: "",
                            icon: "sym_o_more_vert",
                            class: "m-chat-person-menu",
                            "aria-label": _ctx.t('Person')
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_menu, null, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_list, { style: {"min-width":"200px"} }, {
                                    default: _withCtx(() => [
                                      _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                        clickable: "",
                                        "data-person": "rename",
                                        onClick: _ctx.startRename
                                      }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_item_section, null, {
                                            default: _withCtx(() => [
                                              _createTextVNode(_toDisplayString(_ctx.t('Rename')), 1)
                                            ]),
                                            _: 1
                                          })
                                        ]),
                                        _: 1
                                      }, 8, ["onClick"])), [
                                        [_directive_close_popup]
                                      ]),
                                      _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                        clickable: "",
                                        "data-person": "add",
                                        onClick: $event => (_ctx.adding = true)
                                      }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_item_section, null, {
                                            default: _withCtx(() => [
                                              _createTextVNode(_toDisplayString(_ctx.t('Add a conversation, number or address')), 1)
                                            ]),
                                            _: 1
                                          })
                                        ]),
                                        _: 1
                                      }, 8, ["onClick"])), [
                                        [_directive_close_popup]
                                      ]),
                                      (_ctx.person.contactUrl)
                                        ? _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                            key: 0,
                                            clickable: "",
                                            tag: "a",
                                            href: _ctx.person.contactUrl,
                                            "data-person": "contact"
                                          }, {
                                            default: _withCtx(() => [
                                              _createVNode(_component_q_item_section, null, {
                                                default: _withCtx(() => [
                                                  _createTextVNode(_toDisplayString(_ctx.t('Open the contact')), 1)
                                                ]),
                                                _: 1
                                              })
                                            ]),
                                            _: 1
                                          }, 8, ["href"])), [
                                            [_directive_close_popup]
                                          ])
                                        : _createCommentVNode("", true),
                                      (_ctx.person.edited)
                                        ? _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                            key: 1,
                                            clickable: "",
                                            "data-person": "reset",
                                            onClick: $event => (_ctx.$emit('reset'))
                                          }, {
                                            default: _withCtx(() => [
                                              _createVNode(_component_q_item_section, null, {
                                                default: _withCtx(() => [
                                                  _createTextVNode(_toDisplayString(_ctx.t('Undo my changes')), 1)
                                                ]),
                                                _: 1
                                              })
                                            ]),
                                            _: 1
                                          }, 8, ["onClick"])), [
                                            [_directive_close_popup]
                                          ])
                                        : _createCommentVNode("", true)
                                    ]),
                                    _: 1
                                  })
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["aria-label"])
                        ]),
                        _: 1
                      }),
                      (_ctx.renaming)
                        ? (_openBlock(), _createBlock(_component_q_card_section, {
                            key: 0,
                            class: "row items-center no-wrap q-gutter-x-sm q-pt-none"
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_input, {
                                modelValue: _ctx.nameText,
                                "onUpdate:modelValue": $event => ((_ctx.nameText) = $event),
                                dense: "",
                                outlined: "",
                                autofocus: "",
                                class: "col",
                                maxlength: "100",
                                name: "personName",
                                label: _ctx.t('Your name for them'),
                                onKeyup: _withKeys(_ctx.saveName, ["enter"])
                              }, null, 8, ["modelValue", "onUpdate:modelValue", "label", "onKeyup"]),
                              _createVNode(_component_q_btn, {
                                unelevated: "",
                                "no-caps": "",
                                dense: "",
                                color: "primary",
                                label: _ctx.t('Save'),
                                class: "m-chat-person-save",
                                onClick: _ctx.saveName
                              }, null, 8, ["label", "onClick"]),
                              _createVNode(_component_q_btn, {
                                flat: "",
                                "no-caps": "",
                                dense: "",
                                label: _ctx.t('Cancel'),
                                onClick: $event => (_ctx.renaming = false)
                              }, null, 8, ["label", "onClick"])
                            ]),
                            _: 1
                          }))
                        : _createCommentVNode("", true),
                      (_ctx.person.blocked)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 1,
                            class: "q-px-md q-pb-sm text-caption"
                          }, _toDisplayString(_ctx.t('You blocked this person')), 1))
                        : _createCommentVNode("", true),
                      _createVNode(_component_q_list, {
                        class: "m-chat-ways",
                        style: {"min-width":"260px"}
                      }, {
                        default: _withCtx(() => [
                          (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.ways, (way) => {
                            return _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                              key: way.key,
                              clickable: way.usable && !way.current,
                              disable: !way.usable,
                              active: way.current,
                              "data-way": way.network + ':' + way.kind,
                              onClick: $event => (_ctx.choose(way))
                            }, {
                              default: _withCtx(() => [
                                _createVNode(_component_q_item_section, { avatar: "" }, {
                                  default: _withCtx(() => [
                                    _createVNode(_component_q_icon, {
                                      name: way.icon
                                    }, null, 8, ["name"])
                                  ]),
                                  _: 2
                                }, 1024),
                                _createVNode(_component_q_item_section, null, {
                                  default: _withCtx(() => [
                                    _createVNode(_component_q_item_label, null, {
                                      default: _withCtx(() => [
                                        _createTextVNode(_toDisplayString(way.name), 1),
                                        (way.best)
                                          ? (_openBlock(), _createBlock(_component_q_badge, {
                                              key: 0,
                                              color: "primary",
                                              class: "q-ml-xs m-chat-way-best"
                                            }, {
                                              default: _withCtx(() => [
                                                _createTextVNode(_toDisplayString(_ctx.t('Best')), 1)
                                              ]),
                                              _: 1
                                            }))
                                          : _createCommentVNode("", true),
                                        (way.current)
                                          ? (_openBlock(), _createElementBlock("span", {
                                              key: 1,
                                              class: "text-caption m-muted q-ml-xs"
                                            }, _toDisplayString(_ctx.t('Here')), 1))
                                          : _createCommentVNode("", true)
                                      ]),
                                      _: 2
                                    }, 1024),
                                    (way.detail)
                                      ? (_openBlock(), _createBlock(_component_q_item_label, {
                                          key: 0,
                                          caption: "",
                                          class: "ellipsis"
                                        }, {
                                          default: _withCtx(() => [
                                            _createTextVNode(_toDisplayString(way.detail), 1)
                                          ]),
                                          _: 2
                                        }, 1024))
                                      : _createCommentVNode("", true),
                                    _createVNode(_component_q_item_label, {
                                      caption: "",
                                      class: "row no-wrap items-center m-chat-way-label"
                                    }, {
                                      default: _withCtx(() => [
                                        (way.label.icon)
                                          ? (_openBlock(), _createBlock(_component_q_icon, {
                                              key: 0,
                                              name: way.label.icon,
                                              size: "14px",
                                              class: "q-mr-xs"
                                            }, null, 8, ["name"]))
                                          : _createCommentVNode("", true),
                                        _createElementVNode("span", { class: "ellipsis" }, _toDisplayString(way.label.text || way.label.banner), 1)
                                      ]),
                                      _: 2
                                    }, 1024)
                                  ]),
                                  _: 2
                                }, 1024),
                                (way.reason)
                                  ? (_openBlock(), _createBlock(_component_q_item_section, {
                                      key: 0,
                                      side: "",
                                      class: "text-caption"
                                    }, {
                                      default: _withCtx(() => [
                                        _createTextVNode(_toDisplayString(way.reason), 1)
                                      ]),
                                      _: 2
                                    }, 1024))
                                  : _createCommentVNode("", true)
                              ]),
                              _: 2
                            }, 1032, ["clickable", "disable", "active", "data-way", "onClick"])), [
                              [_directive_close_popup, _ctx.closes]
                            ])
                          }), 128))
                        ]),
                        _: 1
                      }),
                      (_ctx.mail)
                        ? (_openBlock(), _createBlock(_component_q_item, {
                            key: 2,
                            clickable: "",
                            class: "m-chat-person-mail",
                            onClick: $event => (_ctx.$emit('mail', _ctx.mail))
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_item_section, { avatar: "" }, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_icon, { name: "sym_o_mail" })
                                ]),
                                _: 1
                              }),
                              _createVNode(_component_q_item_section, null, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_item_label, { class: "ellipsis" }, {
                                    default: _withCtx(() => [
                                      _createTextVNode(_toDisplayString(_ctx.t('Email')) + ": " + _toDisplayString(_ctx.mail.subject || _ctx.t('(no subject)')), 1)
                                    ]),
                                    _: 1
                                  }),
                                  _createVNode(_component_q_item_label, { caption: "" }, {
                                    default: _withCtx(() => [
                                      _createTextVNode(_toDisplayString(_ctx.mailLabel.text), 1)
                                    ]),
                                    _: 1
                                  })
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["onClick"]))
                        : _createCommentVNode("", true),
                      (_ctx.addresses.length)
                        ? (_openBlock(), _createElementBlock(_Fragment, { key: 3 }, [
                            _createVNode(_component_q_separator),
                            (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.addresses, (address) => {
                              return (_openBlock(), _createBlock(_component_q_item, {
                                key: address.addressKey,
                                dense: ""
                              }, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_item_section, null, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_item_label, {
                                        caption: "",
                                        class: "ellipsis"
                                      }, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(address.label), 1)
                                        ]),
                                        _: 2
                                      }, 1024)
                                    ]),
                                    _: 2
                                  }, 1024),
                                  _createVNode(_component_q_item_section, { side: "" }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_btn, {
                                        flat: "",
                                        dense: "",
                                        "no-caps": "",
                                        size: "sm",
                                        label: _ctx.t('Not this person'),
                                        "aria-label": _ctx.notThis(address),
                                        "data-separate": address.addressKey,
                                        onClick: $event => (_ctx.$emit('separate', address.addressKey))
                                      }, null, 8, ["label", "aria-label", "data-separate", "onClick"])
                                    ]),
                                    _: 2
                                  }, 1024)
                                ]),
                                _: 2
                              }, 1024))
                            }), 128))
                          ], 64))
                        : _createCommentVNode("", true),
                      _createVNode(_component_q_dialog, {
                        modelValue: _ctx.adding,
                        "onUpdate:modelValue": $event => ((_ctx.adding) = $event),
                        maximized: _ctx.phone
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_card, {
                            style: _normalizeStyle(_ctx.phone ? '' : 'width:420px;max-width:95vw'),
                            class: "m-chat-person-add"
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_card_section, { class: "text-subtitle1" }, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.addTitle), 1)
                                ]),
                                _: 1
                              }),
                              _createVNode(_component_q_card_section, { class: "q-pt-none" }, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_input, {
                                    modelValue: _ctx.addText,
                                    "onUpdate:modelValue": $event => ((_ctx.addText) = $event),
                                    dense: "",
                                    outlined: "",
                                    autofocus: "",
                                    name: "personAdd",
                                    label: _ctx.t('A name, a number or a mail address'),
                                    onKeyup: _withKeys(_ctx.addTyped, ["enter"])
                                  }, null, 8, ["modelValue", "onUpdate:modelValue", "label", "onKeyup"]),
                                  _createVNode(_component_q_list, {
                                    dense: "",
                                    class: "q-mt-sm"
                                  }, {
                                    default: _withCtx(() => [
                                      (_ctx.typed)
                                        ? (_openBlock(), _createBlock(_component_q_item, {
                                            key: 0,
                                            clickable: "",
                                            "data-add": "typed",
                                            onClick: _ctx.addTyped
                                          }, {
                                            default: _withCtx(() => [
                                              _createVNode(_component_q_item_section, { avatar: "" }, {
                                                default: _withCtx(() => [
                                                  _createVNode(_component_q_icon, {
                                                    name: _ctx.typed.indexOf('email:') === 0 ? 'sym_o_mail' : 'sym_o_call'
                                                  }, null, 8, ["name"])
                                                ]),
                                                _: 1
                                              }),
                                              _createVNode(_component_q_item_section, null, {
                                                default: _withCtx(() => [
                                                  _createTextVNode(_toDisplayString(_ctx.typedLabel), 1)
                                                ]),
                                                _: 1
                                              })
                                            ]),
                                            _: 1
                                          }, 8, ["onClick"]))
                                        : _createCommentVNode("", true),
                                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.picks, (other) => {
                                        return (_openBlock(), _createBlock(_component_q_item, {
                                          key: other.personKey,
                                          clickable: "",
                                          "data-add": other.personKey,
                                          onClick: $event => (_ctx.addPerson(other))
                                        }, {
                                          default: _withCtx(() => [
                                            _createVNode(_component_q_item_section, null, {
                                              default: _withCtx(() => [
                                                _createTextVNode(_toDisplayString(_ctx.otherLabel(other)), 1)
                                              ]),
                                              _: 2
                                            }, 1024)
                                          ]),
                                          _: 2
                                        }, 1032, ["data-add", "onClick"]))
                                      }), 128))
                                    ]),
                                    _: 1
                                  })
                                ]),
                                _: 1
                              }),
                              _createVNode(_component_q_card_actions, { align: "right" }, {
                                default: _withCtx(() => [
                                  _withDirectives(_createVNode(_component_q_btn, {
                                    flat: "",
                                    "no-caps": "",
                                    label: _ctx.t('Cancel')
                                  }, null, 8, ["label"]), [
                                    [_directive_close_popup]
                                  ])
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["style"])
                        ]),
                        _: 1
                      }, 8, ["modelValue", "onUpdate:modelValue", "maximized"])
                    ]),
                    _: 1
                  }))
                : _createCommentVNode("", true)
            }
        } },
        "m-chat-text-members": { hash: "c407eae1", make: function (Vue) {
            const { renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, resolveComponent: _resolveComponent, createVNode: _createVNode, withCtx: _withCtx, toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, createBlock: _createBlock, createCommentVNode: _createCommentVNode, resolveDirective: _resolveDirective, withDirectives: _withDirectives, withKeys: _withKeys, createElementVNode: _createElementVNode } = Vue

            return function render(_ctx, _cache) {
              const _component_q_avatar = _resolveComponent("q-avatar")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item_label = _resolveComponent("q-item-label")
              const _component_q_chip = _resolveComponent("q-chip")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_menu = _resolveComponent("q-menu")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_input = _resolveComponent("q-input")
              const _component_q_select = _resolveComponent("q-select")
              const _component_q_checkbox = _resolveComponent("q-checkbox")
              const _component_m_dialog = _resolveComponent("m-dialog")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_openBlock(), _createElementBlock("div", { class: "m-chat-text-members" }, [
                (_ctx.members.length)
                  ? (_openBlock(), _createBlock(_component_q_list, {
                      key: 0,
                      dense: ""
                    }, {
                      default: _withCtx(() => [
                        (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.members, (member) => {
                          return (_openBlock(), _createBlock(_component_q_item, {
                            key: member.chatActorId,
                            class: "m-chat-text-member",
                            "data-actor": member.chatActorId
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_item_section, { avatar: "" }, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_avatar, {
                                    size: "32px",
                                    class: "m-tonal text-primary",
                                    icon: "sym_o_sms"
                                  })
                                ]),
                                _: 1
                              }),
                              _createVNode(_component_q_item_section, null, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_item_label, null, {
                                    default: _withCtx(() => [
                                      _createTextVNode(_toDisplayString(member.memberName || member.phoneNumber), 1)
                                    ]),
                                    _: 2
                                  }, 1024),
                                  _createVNode(_component_q_item_label, { caption: "" }, {
                                    default: _withCtx(() => [
                                      _createTextVNode(_toDisplayString(member.memberName ? member.phoneNumber + ' · ' : '') + _toDisplayString(_ctx.t('by text from')) + " " + _toDisplayString(member.ourNumber), 1)
                                    ]),
                                    _: 2
                                  }, 1024),
                                  (_ctx.stateText(member))
                                    ? (_openBlock(), _createBlock(_component_q_item_label, {
                                        key: 0,
                                        caption: "",
                                        class: "text-warning"
                                      }, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(_ctx.stateText(member)), 1)
                                        ]),
                                        _: 2
                                      }, 1024))
                                    : _createCommentVNode("", true)
                                ]),
                                _: 2
                              }, 1024),
                              _createVNode(_component_q_item_section, {
                                side: "",
                                class: "row no-wrap items-center"
                              }, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_chip, {
                                    dense: "",
                                    square: "",
                                    icon: "sym_o_sms",
                                    class: "m-tonal text-info"
                                  }, {
                                    default: _withCtx(() => [
                                      _createTextVNode(_toDisplayString(_ctx.t('Text')), 1)
                                    ]),
                                    _: 1
                                  }),
                                  (_ctx.canModerate)
                                    ? (_openBlock(), _createBlock(_component_q_btn, {
                                        key: 0,
                                        flat: "",
                                        round: "",
                                        dense: "",
                                        size: "sm",
                                        icon: "sym_o_more_vert",
                                        "aria-label": _ctx.t('Member')
                                      }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_menu, {
                                            anchor: "bottom right",
                                            self: "top right"
                                          }, {
                                            default: _withCtx(() => [
                                              _createVNode(_component_q_list, {
                                                dense: "",
                                                style: {"min-width":"180px"}
                                              }, {
                                                default: _withCtx(() => [
                                                  _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                                    clickable: "",
                                                    onClick: $event => (_ctx.rename(member))
                                                  }, {
                                                    default: _withCtx(() => [
                                                      _createVNode(_component_q_item_section, null, {
                                                        default: _withCtx(() => [
                                                          _createTextVNode(_toDisplayString(_ctx.t('Rename')), 1)
                                                        ]),
                                                        _: 1
                                                      })
                                                    ]),
                                                    _: 1
                                                  }, 8, ["onClick"])), [
                                                    [_directive_close_popup]
                                                  ]),
                                                  _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                                    clickable: "",
                                                    onClick: $event => (_ctx.remove(member))
                                                  }, {
                                                    default: _withCtx(() => [
                                                      _createVNode(_component_q_item_section, { class: "text-negative" }, {
                                                        default: _withCtx(() => [
                                                          _createTextVNode(_toDisplayString(_ctx.t('Take out of the room')), 1)
                                                        ]),
                                                        _: 1
                                                      })
                                                    ]),
                                                    _: 1
                                                  }, 8, ["onClick"])), [
                                                    [_directive_close_popup]
                                                  ])
                                                ]),
                                                _: 2
                                              }, 1024)
                                            ]),
                                            _: 2
                                          }, 1024)
                                        ]),
                                        _: 2
                                      }, 1032, ["aria-label"]))
                                    : _createCommentVNode("", true)
                                ]),
                                _: 2
                              }, 1024)
                            ]),
                            _: 2
                          }, 1032, ["data-actor"]))
                        }), 128))
                      ]),
                      _: 1
                    }))
                  : _createCommentVNode("", true),
                (_ctx.canAdd)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 1,
                      class: "q-px-sm q-pb-sm"
                    }, [
                      _createVNode(_component_q_btn, {
                        flat: "",
                        dense: "",
                        "no-caps": "",
                        color: "primary",
                        icon: "sym_o_add_call",
                        label: _ctx.t('Add by phone number'),
                        class: "m-chat-text-add",
                        onClick: _ctx.openAdd
                      }, null, 8, ["label", "onClick"])
                    ]))
                  : _createCommentVNode("", true),
                _createVNode(_component_m_dialog, {
                  modelValue: _ctx.adding,
                  "onUpdate:modelValue": $event => ((_ctx.adding) = $event),
                  title: _ctx.t('Add by phone number'),
                  width: "480"
                }, {
                  default: _withCtx(() => [
                    _createVNode(_component_q_input, {
                      modelValue: _ctx.form.phoneNumber,
                      "onUpdate:modelValue": $event => ((_ctx.form.phoneNumber) = $event),
                      type: "tel",
                      dense: "",
                      outlined: "",
                      "stack-label": "",
                      autofocus: "",
                      label: _ctx.t('Phone number'),
                      name: "textMemberNumber",
                      onBlur: _ctx.check,
                      onKeyup: _withKeys(_ctx.check, ["enter"])
                    }, null, 8, ["modelValue", "onUpdate:modelValue", "label", "onBlur", "onKeyup"]),
                    _createVNode(_component_q_input, {
                      modelValue: _ctx.form.memberName,
                      "onUpdate:modelValue": $event => ((_ctx.form.memberName) = $event),
                      dense: "",
                      outlined: "",
                      "stack-label": "",
                      maxlength: "60",
                      class: "q-mt-sm",
                      label: _ctx.t('Their name in this room'),
                      name: "textMemberName"
                    }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                    (_ctx.numberOptions.length > 1)
                      ? (_openBlock(), _createBlock(_component_q_select, {
                          key: 0,
                          modelValue: _ctx.form.ourNumber,
                          "onUpdate:modelValue": $event => ((_ctx.form.ourNumber) = $event),
                          options: _ctx.numberOptions,
                          "emit-value": "",
                          "map-options": "",
                          dense: "",
                          outlined: "",
                          "stack-label": "",
                          class: "q-mt-sm",
                          label: _ctx.t('Text from'),
                          name: "textMemberFrom"
                        }, null, 8, ["modelValue", "onUpdate:modelValue", "options", "label"]))
                      : _createCommentVNode("", true),
                    (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.takenChoices, (choice) => {
                      return (_openBlock(), _createElementBlock("div", {
                        key: choice.phoneNumber,
                        class: "text-caption text-warning q-mt-xs m-chat-text-taken"
                      }, _toDisplayString(choice.phoneNumber) + ": " + _toDisplayString(_ctx.takenText(choice)), 1))
                    }), 128)),
                    (_ctx.pairWarning)
                      ? (_openBlock(), _createElementBlock("div", {
                          key: 1,
                          class: "text-caption text-warning q-mt-xs m-chat-text-pair-warning"
                        }, _toDisplayString(_ctx.pairWarningText()), 1))
                      : _createCommentVNode("", true),
                    _createVNode(_component_q_checkbox, {
                      modelValue: _ctx.form.consent,
                      "onUpdate:modelValue": $event => ((_ctx.form.consent) = $event),
                      class: "q-mt-sm",
                      label: _ctx.t('This person agreed to get the room\'s texts'),
                      name: "textMemberConsent"
                    }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                    _createElementVNode("div", { class: "text-caption m-muted q-mt-sm" }, _toDisplayString(_ctx.costNote), 1),
                    _createElementVNode("div", { class: "row justify-end q-mt-md" }, [
                      _createVNode(_component_q_btn, {
                        unelevated: "",
                        "no-caps": "",
                        color: "primary",
                        label: _ctx.t('Add'),
                        disable: !_ctx.canSubmit,
                        loading: _ctx.busy,
                        class: "m-chat-text-submit",
                        onClick: _ctx.add
                      }, null, 8, ["label", "disable", "loading", "onClick"])
                    ])
                  ]),
                  _: 1
                }, 8, ["modelValue", "onUpdate:modelValue", "title"])
              ]))
            }
        } },
        "m-chat-verification": { hash: "2f682fbe", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, createBlock: _createBlock, createVNode: _createVNode, Fragment: _Fragment, renderList: _renderList, withCtx: _withCtx } = Vue

            return function render(_ctx, _cache) {
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_card = _resolveComponent("q-card")

              return (_openBlock(), _createBlock(_component_q_card, {
                flat: "",
                bordered: "",
                class: "q-pa-md m-chat-verification",
                "data-flow": _ctx.v.flowId,
                "data-user": _ctx.v.otherUserId
              }, {
                default: _withCtx(() => [
                  _createElementVNode("div", { class: "text-subtitle1" }, _toDisplayString(_ctx.title), 1),
                  (_ctx.v.done)
                    ? (_openBlock(), _createElementBlock("div", {
                        key: 0,
                        class: "text-positive m-chat-verification-done"
                      }, _toDisplayString(_ctx.t('Verified')), 1))
                    : (_ctx.v.cancelled)
                      ? (_openBlock(), _createElementBlock(_Fragment, { key: 1 }, [
                          _createElementVNode("div", { class: "m-muted m-chat-verification-ended" }, [
                            _createTextVNode(_toDisplayString(_ctx.endedText) + " ", 1),
                            (_ctx.v.cancelReason && !_ctx.v.timedOut)
                              ? (_openBlock(), _createElementBlock("span", { key: 0 }, "(" + _toDisplayString(_ctx.v.cancelReason) + ")", 1))
                              : _createCommentVNode("", true)
                          ]),
                          _createElementVNode("div", { class: "row q-gutter-xs q-mt-xs" }, [
                            (_ctx.canRetry)
                              ? (_openBlock(), _createBlock(_component_q_btn, {
                                  key: 0,
                                  unelevated: "",
                                  "no-caps": "",
                                  color: "primary",
                                  label: _ctx.t('Try again'),
                                  class: "m-chat-verification-retry",
                                  onClick: _ctx.retry
                                }, null, 8, ["label", "onClick"]))
                              : _createCommentVNode("", true),
                            _createVNode(_component_q_btn, {
                              flat: "",
                              "no-caps": "",
                              label: _ctx.t('Dismiss'),
                              onClick: _ctx.dismiss
                            }, null, 8, ["label", "onClick"])
                          ])
                        ], 64))
                      : (_openBlock(), _createElementBlock(_Fragment, { key: 2 }, [
                          (_ctx.v.started && !_ctx.v.emojis && !_ctx.v.qrImage && !_ctx.v.scanned)
                            ? (_openBlock(), _createElementBlock("div", {
                                key: 0,
                                class: "m-muted q-my-sm m-chat-verification-waiting",
                                role: "status"
                              }, [
                                _createTextVNode(_toDisplayString(_ctx.t('Waiting for the other device…')), 1),
                                (_ctx.v.remainingMs)
                                  ? (_openBlock(), _createElementBlock("span", { key: 0 }, _toDisplayString(_ctx.timeLeft(_ctx.v.remainingMs)), 1))
                                  : _createCommentVNode("", true)
                              ]))
                            : (_ctx.v.confirmed)
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 1,
                                  class: "m-muted q-my-sm m-chat-verification-waiting",
                                  role: "status"
                                }, _toDisplayString(_ctx.t('Waiting for the other device to confirm')), 1))
                              : _createCommentVNode("", true),
                          (_ctx.v.emojis)
                            ? (_openBlock(), _createElementBlock("div", {
                                key: 2,
                                class: "row q-gutter-md q-my-sm m-chat-verification-emoji"
                              }, [
                                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.v.emojis, (e) => {
                                  return (_openBlock(), _createElementBlock("div", {
                                    key: e.description,
                                    class: "column items-center"
                                  }, [
                                    _createElementVNode("span", { style: {"font-size":"32px"} }, _toDisplayString(e.symbol), 1),
                                    _createElementVNode("span", { class: "text-caption" }, _toDisplayString(_ctx.t(e.description)), 1)
                                  ]))
                                }), 128))
                              ]))
                            : _createCommentVNode("", true),
                          (_ctx.v.emojis)
                            ? (_openBlock(), _createElementBlock("div", {
                                key: 3,
                                class: "text-caption m-muted"
                              }, _toDisplayString(_ctx.t('Do the same emoji show on the other device, in the same order?')), 1))
                            : _createCommentVNode("", true),
                          (_ctx.v.qrImage && !_ctx.v.emojis)
                            ? (_openBlock(), _createElementBlock("img", {
                                key: 4,
                                src: _ctx.v.qrImage,
                                alt: "QR",
                                style: {"width":"220px","height":"220px"},
                                class: "q-my-sm"
                              }, null, 8, ["src"]))
                            : _createCommentVNode("", true),
                          _createElementVNode("div", { class: "row q-gutter-xs q-mt-xs" }, [
                            (!_ctx.v.weStarted && _ctx.v.phase === 'requested')
                              ? (_openBlock(), _createBlock(_component_q_btn, {
                                  key: 0,
                                  unelevated: "",
                                  "no-caps": "",
                                  color: "primary",
                                  label: _ctx.t('Accept'),
                                  class: "m-chat-verification-accept",
                                  onClick: $event => (_ctx.step('accept'))
                                }, null, 8, ["label", "onClick"]))
                              : _createCommentVNode("", true),
                            (_ctx.v.ready && !_ctx.v.emojis)
                              ? (_openBlock(), _createBlock(_component_q_btn, {
                                  key: 1,
                                  flat: "",
                                  "no-caps": "",
                                  icon: "sym_o_mood",
                                  label: _ctx.t('Compare emoji'),
                                  class: "m-chat-verification-sas",
                                  onClick: $event => (_ctx.step('sas'))
                                }, null, 8, ["label", "onClick"]))
                              : _createCommentVNode("", true),
                            (_ctx.v.ready && !_ctx.v.emojis && !_ctx.v.qrImage)
                              ? (_openBlock(), _createBlock(_component_q_btn, {
                                  key: 2,
                                  flat: "",
                                  "no-caps": "",
                                  icon: "sym_o_qr_code_2",
                                  label: _ctx.t('Show a QR code'),
                                  onClick: $event => (_ctx.step('showQr'))
                                }, null, 8, ["label", "onClick"]))
                              : _createCommentVNode("", true),
                            (_ctx.v.ready && !_ctx.v.emojis && _ctx.canScan)
                              ? (_openBlock(), _createBlock(_component_q_btn, {
                                  key: 3,
                                  flat: "",
                                  "no-caps": "",
                                  icon: "sym_o_qr_code_scanner",
                                  label: _ctx.t('Scan their code'),
                                  onClick: _ctx.scan
                                }, null, 8, ["label", "onClick"]))
                              : _createCommentVNode("", true),
                            (_ctx.v.scanned)
                              ? (_openBlock(), _createBlock(_component_q_btn, {
                                  key: 4,
                                  unelevated: "",
                                  "no-caps": "",
                                  color: "primary",
                                  label: _ctx.t('They scanned it'),
                                  onClick: $event => (_ctx.step('qrConfirm'))
                                }, null, 8, ["label", "onClick"]))
                              : _createCommentVNode("", true),
                            (_ctx.v.emojis && !_ctx.v.confirmed)
                              ? (_openBlock(), _createBlock(_component_q_btn, {
                                  key: 5,
                                  unelevated: "",
                                  "no-caps": "",
                                  color: "primary",
                                  label: _ctx.t('They match'),
                                  class: "m-chat-verification-match",
                                  onClick: $event => (_ctx.step('confirm'))
                                }, null, 8, ["label", "onClick"]))
                              : _createCommentVNode("", true),
                            (_ctx.v.emojis && !_ctx.v.confirmed)
                              ? (_openBlock(), _createBlock(_component_q_btn, {
                                  key: 6,
                                  flat: "",
                                  "no-caps": "",
                                  color: "negative",
                                  label: _ctx.t('They differ'),
                                  onClick: $event => (_ctx.step('mismatch'))
                                }, null, 8, ["label", "onClick"]))
                              : _createCommentVNode("", true),
                            _createVNode(_component_q_btn, {
                              flat: "",
                              "no-caps": "",
                              label: _ctx.t('Cancel'),
                              onClick: $event => (_ctx.step('cancel'))
                            }, null, 8, ["label", "onClick"])
                          ])
                        ], 64))
                ]),
                _: 1
              }, 8, ["data-flow", "data-user"]))
            }
        } },
        "m-chatter": { hash: "f216e4d0", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, createVNode: _createVNode, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, normalizeClass: _normalizeClass } = Vue

            return function render(_ctx, _cache) {
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_m_dynamic_container = _resolveComponent("m-dynamic-container")
              const _component_m_record_boards = _resolveComponent("m-record-boards")

              return (_ctx.loadUrl)
                ? (_openBlock(), _createElementBlock("div", {
                    key: 0,
                    class: _normalizeClass('m-record-panel m-record-panel-' + _ctx.kind)
                  }, [
                    (_ctx.canFloat)
                      ? (_openBlock(), _createElementBlock("div", {
                          key: 0,
                          class: "row justify-end"
                        }, [
                          _createVNode(_component_q_btn, {
                            flat: "",
                            dense: "",
                            round: "",
                            size: "sm",
                            icon: "sym_o_open_in_new",
                            class: "m-record-panel-float",
                            "aria-label": _ctx.$root.labels.openInWindow,
                            onClick: _ctx.float
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_tooltip, null, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.$root.labels.openInWindow), 1)
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["aria-label", "onClick"])
                        ]))
                      : _createCommentVNode("", true),
                    _createVNode(_component_m_dynamic_container, {
                      ref: "container",
                      id: _ctx.containerId,
                      url: _ctx.loadUrl
                    }, null, 8, ["id", "url"]),
                    _createVNode(_component_m_record_boards, { record: _ctx.record }, null, 8, ["record"])
                  ], 2))
                : _createCommentVNode("", true)
            }
        } },
        "m-check": { hash: "c2046068", make: function (Vue) {
            const { resolveComponent: _resolveComponent, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, withCtx: _withCtx, createElementBlock: _createElementBlock, Fragment: _Fragment, createSlots: _createSlots, createVNode: _createVNode, mergeProps: _mergeProps } = Vue

            return function render(_ctx, _cache) {
              const _component_q_toggle = _resolveComponent("q-toggle")
              const _component_q_checkbox = _resolveComponent("q-checkbox")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_option_group = _resolveComponent("q-option-group")
              const _component_m_field = _resolveComponent("m-field")

              return (!_ctx.options.length && _ctx.toggle)
                ? (_openBlock(), _createBlock(_component_q_toggle, {
                    key: 0,
                    dense: "",
                    size: "xs",
                    "model-value": _ctx.local,
                    "onUpdate:modelValue": _ctx.onInput,
                    "true-value": _ctx.trueValue,
                    "false-value": _ctx.falseValue,
                    label: _ctx.singleLabel,
                    name: _ctx.name,
                    id: _ctx.id,
                    form: _ctx.form,
                    disable: _ctx.disable
                  }, null, 8, ["model-value", "onUpdate:modelValue", "true-value", "false-value", "label", "name", "id", "form", "disable"]))
                : (!_ctx.options.length)
                  ? (_openBlock(), _createBlock(_component_q_checkbox, {
                      key: 1,
                      dense: "",
                      size: "xs",
                      "model-value": _ctx.local,
                      "onUpdate:modelValue": _ctx.onInput,
                      "true-value": _ctx.trueValue,
                      "false-value": _ctx.falseValue,
                      label: _ctx.singleLabel,
                      name: _ctx.name,
                      id: _ctx.id,
                      form: _ctx.form,
                      disable: _ctx.disable
                    }, null, 8, ["model-value", "onUpdate:modelValue", "true-value", "false-value", "label", "name", "id", "form", "disable"]))
                  : (!_ctx.noWrapper)
                    ? (_openBlock(), _createBlock(_component_m_field, _mergeProps({
                        key: 2,
                        borderless: "",
                        class: "m-field-group",
                        label: _ctx.label,
                        "bg-color": _ctx.bg,
                        disable: _ctx.disable
                      }, _ctx.errorAttrs), {
                        default: _withCtx(() => [
                          (_ctx.tooltip)
                            ? (_openBlock(), _createBlock(_component_q_tooltip, { key: 0 }, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.tooltip), 1)
                                ]),
                                _: 1
                              }))
                            : _createCommentVNode("", true),
                          _createVNode(_component_q_option_group, {
                            type: "checkbox",
                            inline: "",
                            dense: "",
                            size: "sm",
                            options: _ctx.options,
                            "model-value": _ctx.local,
                            "onUpdate:modelValue": _ctx.onInput,
                            name: _ctx.name,
                            id: _ctx.id,
                            disable: _ctx.disable
                          }, _createSlots({ _: 2 }, [
                            (_ctx.needsOptionName)
                              ? {
                                  name: "label",
                                  fn: _withCtx((option) => [
                                    (_ctx.blankOptionLabel(option))
                                      ? (_openBlock(), _createElementBlock("span", {
                                          key: 0,
                                          class: "m-visually-hidden"
                                        }, _toDisplayString(_ctx.tooltip || _ctx.label), 1))
                                      : (_openBlock(), _createElementBlock(_Fragment, { key: 1 }, [
                                          _createTextVNode(_toDisplayString(option.label), 1)
                                        ], 64))
                                  ]),
                                  key: "0"
                                }
                              : undefined
                          ]), 1032, ["options", "model-value", "onUpdate:modelValue", "name", "id", "disable"])
                        ]),
                        _: 1
                      }, 16, ["label", "bg-color", "disable"]))
                    : (_openBlock(), _createBlock(_component_q_option_group, {
                        key: 3,
                        type: "checkbox",
                        inline: "",
                        dense: "",
                        size: "sm",
                        options: _ctx.options,
                        "model-value": _ctx.local,
                        "onUpdate:modelValue": _ctx.onInput,
                        name: _ctx.name,
                        id: _ctx.id,
                        disable: _ctx.disable
                      }, _createSlots({ _: 2 }, [
                        (_ctx.needsOptionName)
                          ? {
                              name: "label",
                              fn: _withCtx((option) => [
                                (_ctx.blankOptionLabel(option))
                                  ? (_openBlock(), _createElementBlock("span", {
                                      key: 0,
                                      class: "m-visually-hidden"
                                    }, _toDisplayString(_ctx.tooltip || _ctx.label), 1))
                                  : (_openBlock(), _createElementBlock(_Fragment, { key: 1 }, [
                                      _createTextVNode(_toDisplayString(option.label), 1)
                                    ], 64))
                              ]),
                              key: "0"
                            }
                          : undefined
                      ]), 1032, ["options", "model-value", "onUpdate:modelValue", "name", "id", "disable"]))
            }
        } },
        "m-checkbox-set": { hash: "94e2c135", make: function (Vue) {
            const { renderSlot: _renderSlot, openBlock: _openBlock, createElementBlock: _createElementBlock } = Vue

            return function render(_ctx, _cache) {
              return (_openBlock(), _createElementBlock("span", { class: "checkbox-set" }, [
                _renderSlot(_ctx.$slots, "default", {
                  checkboxAllState: _ctx.checkboxAllState,
                  setCheckboxAllState: _ctx.setCheckboxAllState,
                  checkboxStates: _ctx.checkboxStates,
                  clickCheckbox: _ctx.clickCheckbox,
                  addCheckboxParameters: _ctx.addCheckboxParameters
                })
              ]))
            }
        } },
        "m-code": { hash: "83b1b6c5", make: function (Vue) {
            const { renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, createElementVNode: _createElementVNode, normalizeClass: _normalizeClass } = Vue

            return function render(_ctx, _cache) {
              return (_openBlock(), _createElementBlock("div", {
                class: _normalizeClass(["m-code", {'m-code-numbered': _ctx.lineNumbers}]),
                id: _ctx.id
              }, [
                _createElementVNode("table", { class: "m-code-table" }, [
                  _createElementVNode("tbody", null, [
                    (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.lines, (line, index) => {
                      return (_openBlock(), _createElementBlock("tr", {
                        key: index,
                        class: _normalizeClass({'m-code-marked': _ctx.marked.has(index + 1)}),
                        "data-line-row": index + 1
                      }, [
                        (_ctx.lineNumbers)
                          ? (_openBlock(), _createElementBlock("td", {
                              key: 0,
                              class: "m-code-number",
                              "data-line": index + 1
                            }, null, 8, ["data-line"]))
                          : _createCommentVNode("", true),
                        _createElementVNode("td", { class: "m-code-line" }, [
                          _createElementVNode("code", {
                            class: "hljs",
                            innerHTML: line || ' '
                          }, null, 8, ["innerHTML"])
                        ])
                      ], 10, ["data-line-row"]))
                    }), 128))
                  ])
                ])
              ], 10, ["id"]))
            }
        } },
        "m-coedit": { hash: "148d829f", make: function (Vue) {
            const { renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, resolveComponent: _resolveComponent, createBlock: _createBlock, createVNode: _createVNode, toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, mergeProps: _mergeProps, createCommentVNode: _createCommentVNode } = Vue

            return function render(_ctx, _cache) {
              const _component_m_avatar = _resolveComponent("m-avatar")
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_m_rich_text = _resolveComponent("m-rich-text")

              return (_openBlock(), _createElementBlock("div", {
                class: "m-coedit",
                "data-state": _ctx.status.state
              }, [
                _createElementVNode("div", {
                  class: "m-coedit-presence row items-center no-wrap",
                  role: "status"
                }, [
                  (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.people, (person) => {
                    return (_openBlock(), _createBlock(_component_m_avatar, {
                      key: person.key,
                      class: "m-coedit-peer",
                      name: person.name,
                      "user-id": person.userId,
                      size: "22px",
                      tooltip: ""
                    }, null, 8, ["name", "user-id"]))
                  }), 128)),
                  _createVNode(_component_q_icon, {
                    name: _ctx.stateIcon,
                    size: "16px",
                    class: "m-coedit-state-icon"
                  }, null, 8, ["name"]),
                  _createElementVNode("span", { class: "m-coedit-state text-caption" }, _toDisplayString(_ctx.t(_ctx.stateLabel)), 1)
                ]),
                (_ctx.collab)
                  ? (_openBlock(), _createBlock(_component_m_rich_text, _mergeProps({
                      key: 0,
                      ref: "editor"
                    }, _ctx.$attrs, {
                      collab: _ctx.collab,
                      light: _ctx.light,
                      placeholder: _ctx.placeholder,
                      rows: _ctx.rows,
                      readonly: _ctx.readonly || (_ctx.joinedOnce && !_ctx.canEdit),
                      disable: !_ctx.joinedOnce,
                      "plain-toggle": false,
                      onFailed: _ctx.editorFailed
                    }), null, 16, ["collab", "light", "placeholder", "rows", "readonly", "disable", "onFailed"]))
                  : _createCommentVNode("", true)
              ], 8, ["data-state"]))
            }
        } },
        "m-container-box": { hash: "7c77d94e", make: function (Vue) {
            const { toDisplayString: _toDisplayString, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, renderSlot: _renderSlot, createElementVNode: _createElementVNode, resolveComponent: _resolveComponent, createVNode: _createVNode, withModifiers: _withModifiers, normalizeClass: _normalizeClass, withCtx: _withCtx, vShow: _vShow, withDirectives: _withDirectives, createBlock: _createBlock } = Vue

            return function render(_ctx, _cache) {
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_separator = _resolveComponent("q-separator")
              const _component_q_card_section = _resolveComponent("q-card-section")
              const _component_q_slide_transition = _resolveComponent("q-slide-transition")
              const _component_q_card = _resolveComponent("q-card")

              return (_openBlock(), _createBlock(_component_q_card, {
                flat: "",
                bordered: "",
                class: _normalizeClass(["q-ma-sm m-container-box", _ctx.boxClass])
              }, {
                default: _withCtx(() => [
                  _createElementVNode("div", {
                    class: _normalizeClass(["m-box-head row items-center q-py-xs q-px-sm", {'m-box-has-toolbar': !!_ctx.$slots.toolbar}]),
                    onClick: _withModifiers(_ctx.toggleBody, ["self"])
                  }, [
                    _createElementVNode("div", { class: "m-box-heading row items-center" }, [
                      (_ctx.title && _ctx.title.length)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 0,
                            class: "m-box-title text-subtitle1 text-weight-medium cursor-pointer",
                            onClick: _ctx.toggleBody
                          }, _toDisplayString(_ctx.title), 9, ["onClick"]))
                        : _createCommentVNode("", true),
                      _renderSlot(_ctx.$slots, "header")
                    ]),
                    (_ctx.$slots.toolbar)
                      ? (_openBlock(), _createElementBlock("div", {
                          key: 0,
                          class: "m-box-toolbar row items-center"
                        }, [
                          _renderSlot(_ctx.$slots, "toolbar")
                        ]))
                      : _createCommentVNode("", true),
                    _createVNode(_component_q_btn, {
                      class: "m-box-toggle m-muted",
                      flat: "",
                      round: "",
                      dense: "",
                      size: "sm",
                      "aria-label": _ctx.toggleLabel,
                      "aria-expanded": String(_ctx.isBodyOpen),
                      icon: _ctx.isBodyOpen ? 'expand_less' : 'expand_more',
                      onClick: _ctx.toggleBody
                    }, null, 8, ["aria-label", "aria-expanded", "icon", "onClick"])
                  ], 10, ["onClick"]),
                  _createVNode(_component_q_slide_transition, null, {
                    default: _withCtx(() => [
                      _withDirectives(_createElementVNode("div", { class: "m-box-content" }, [
                        _createVNode(_component_q_separator),
                        _createVNode(_component_q_card_section, null, {
                          default: _withCtx(() => [
                            _renderSlot(_ctx.$slots, "default")
                          ]),
                          _: 3
                        })
                      ], 512), [
                        [_vShow, _ctx.isBodyOpen]
                      ])
                    ]),
                    _: 3
                  })
                ]),
                _: 3
              }, 8, ["class"]))
            }
        } },
        "m-container-dialog": { hash: "b6b35192", make: function (Vue) {
            const { renderSlot: _renderSlot, toDisplayString: _toDisplayString, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, resolveComponent: _resolveComponent, normalizeClass: _normalizeClass, withCtx: _withCtx, createVNode: _createVNode, createTextVNode: _createTextVNode, createBlock: _createBlock, createElementVNode: _createElementVNode } = Vue

            return function render(_ctx, _cache) {
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_m_dialog = _resolveComponent("m-dialog")

              return (_openBlock(), _createElementBlock("span", null, [
                _createElementVNode("span", {
                  onClick: $event => (_ctx.show()),
                  "data-shortcut": _ctx.shortcut || undefined,
                  "data-dialog-id": _ctx.id || undefined
                }, [
                  _renderSlot(_ctx.$slots, "button", {}, () => [
                    _createVNode(_component_q_btn, {
                      dense: "",
                      unelevated: "",
                      "no-caps": "",
                      icon: _ctx.buttonIcon,
                      label: _ctx.buttonText,
                      "aria-label": !_ctx.buttonText ? (_ctx.tooltip || _ctx.title) : undefined,
                      "aria-keyshortcuts": _ctx.shortcut ? _ctx.moqui.keymap.shortcutAria(_ctx.shortcut) : undefined,
                      class: _normalizeClass(_ctx.moqui.tonalClass(_ctx.color, _ctx.buttonClass))
                    }, {
                      default: _withCtx(() => [
                        (_ctx.shortcut)
                          ? (_openBlock(), _createElementBlock("span", {
                              key: 0,
                              class: "m-kbd m-shortcut",
                              "aria-hidden": "true"
                            }, _toDisplayString(_ctx.shortcut), 1))
                          : _createCommentVNode("", true)
                      ]),
                      _: 1
                    }, 8, ["icon", "label", "aria-label", "aria-keyshortcuts", "class"])
                  ]),
                  (_ctx.tooltip)
                    ? (_openBlock(), _createBlock(_component_q_tooltip, { key: 0 }, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.tooltip), 1)
                        ]),
                        _: 1
                      }))
                    : _createCommentVNode("", true)
                ], 8, ["onClick", "data-shortcut", "data-dialog-id"]),
                _createVNode(_component_m_dialog, {
                  ref: "dialog",
                  modelValue: _ctx.isShown,
                  "onUpdate:modelValue": $event => ((_ctx.isShown) = $event),
                  id: _ctx.id,
                  title: _ctx.title,
                  color: _ctx.color,
                  width: _ctx.width,
                  instant: _ctx.reopened
                }, {
                  default: _withCtx(() => [
                    _renderSlot(_ctx.$slots, "default")
                  ]),
                  _: 3
                }, 8, ["modelValue", "onUpdate:modelValue", "id", "title", "color", "width", "instant"])
              ]))
            }
        } },
        "m-container-split": { hash: "7ec2b534", make: function (Vue) {
            const { resolveComponent: _resolveComponent, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, renderSlot: _renderSlot, vShow: _vShow, withDirectives: _withDirectives, createElementBlock: _createElementBlock, normalizeStyle: _normalizeStyle, withCtx: _withCtx, createVNode: _createVNode, normalizeClass: _normalizeClass } = Vue

            return function render(_ctx, _cache) {
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_splitter = _resolveComponent("q-splitter")

              return (_openBlock(), _createElementBlock("div", {
                ref: "root",
                class: _normalizeClass(["m-container-split", {'m-split-stacked': _ctx.layout.stacked, 'm-split-right': _ctx.right, 'm-split-selected': _ctx.selected}]),
                id: _ctx.id,
                "data-stacked": _ctx.layout.stacked ? 'true' : 'false'
              }, [
                _createVNode(_component_q_splitter, {
                  "model-value": _ctx.layout.side,
                  "onUpdate:modelValue": _ctx.drag,
                  unit: "px",
                  limits: [_ctx.layout.min, _ctx.layout.max],
                  reverse: _ctx.right,
                  disable: _ctx.layout.stacked,
                  style: _normalizeStyle(_ctx.paneHeight ? {height: _ctx.paneHeight} : undefined),
                  "separator-class": "m-split-separator"
                }, {
                  before: _withCtx(() => [
                    (_ctx.right)
                      ? _withDirectives((_openBlock(), _createElementBlock("div", {
                          key: 0,
                          class: "m-split-main"
                        }, [
                          (_ctx.backShown)
                            ? (_openBlock(), _createBlock(_component_q_btn, {
                                key: 0,
                                flat: "",
                                dense: "",
                                "no-caps": "",
                                icon: "arrow_back",
                                label: _ctx.backLabel,
                                class: "m-split-back",
                                onClick: _ctx.back
                              }, null, 8, ["label", "onClick"]))
                            : _createCommentVNode("", true),
                          _renderSlot(_ctx.$slots, "main")
                        ], 512)), [
                          [_vShow, _ctx.showMain]
                        ])
                      : _withDirectives((_openBlock(), _createElementBlock("div", {
                          key: 1,
                          class: "m-split-side"
                        }, [
                          _renderSlot(_ctx.$slots, "side")
                        ], 512)), [
                          [_vShow, _ctx.showSide]
                        ])
                  ]),
                  after: _withCtx(() => [
                    (_ctx.right)
                      ? _withDirectives((_openBlock(), _createElementBlock("div", {
                          key: 0,
                          class: "m-split-side"
                        }, [
                          _renderSlot(_ctx.$slots, "side")
                        ], 512)), [
                          [_vShow, _ctx.showSide]
                        ])
                      : _withDirectives((_openBlock(), _createElementBlock("div", {
                          key: 1,
                          class: "m-split-main"
                        }, [
                          (_ctx.backShown)
                            ? (_openBlock(), _createBlock(_component_q_btn, {
                                key: 0,
                                flat: "",
                                dense: "",
                                "no-caps": "",
                                icon: "arrow_back",
                                label: _ctx.backLabel,
                                class: "m-split-back",
                                onClick: _ctx.back
                              }, null, 8, ["label", "onClick"]))
                            : _createCommentVNode("", true),
                          _renderSlot(_ctx.$slots, "main")
                        ], 512)), [
                          [_vShow, _ctx.showMain]
                        ])
                  ]),
                  _: 3
                }, 8, ["model-value", "onUpdate:modelValue", "limits", "reverse", "disable", "style"])
              ], 10, ["id", "data-stacked"]))
            }
        } },
        "m-date-period": { hash: "5cc75b5e", make: function (Vue) {
            const { resolveComponent: _resolveComponent, createVNode: _createVNode, toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, withCtx: _withCtx, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, createBlock: _createBlock, createElementVNode: _createElementVNode } = Vue

            return function render(_ctx, _cache) {
              const _component_m_date_time = _resolveComponent("m-date-time")
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_date = _resolveComponent("q-date")
              const _component_q_popup_proxy = _resolveComponent("q-popup-proxy")
              const _component_q_select = _resolveComponent("q-select")
              const _component_q_menu = _resolveComponent("q-menu")
              const _component_q_input = _resolveComponent("q-input")

              return (_ctx.fromThruMode)
                ? (_openBlock(), _createElementBlock("div", {
                    key: 0,
                    class: "row"
                  }, [
                    _createVNode(_component_m_date_time, {
                      name: _ctx.name+'_from',
                      id: _ctx.id+'_from',
                      label: _ctx.label+' From',
                      form: _ctx.form,
                      type: _ctx.fromThruType,
                      modelValue: _ctx.fields[_ctx.name+'_from'],
                      "onUpdate:modelValue": $event => ((_ctx.fields[_ctx.name+'_from']) = $event)
                    }, null, 8, ["name", "id", "label", "form", "type", "modelValue", "onUpdate:modelValue"]),
                    _createVNode(_component_q_icon, {
                      class: "q-my-auto",
                      name: "remove"
                    }),
                    _createVNode(_component_m_date_time, {
                      name: _ctx.name+'_thru',
                      id: _ctx.id+'_thru',
                      label: _ctx.label+' Thru',
                      form: _ctx.form,
                      type: _ctx.fromThruType,
                      modelValue: _ctx.fields[_ctx.name+'_thru'],
                      "onUpdate:modelValue": $event => ((_ctx.fields[_ctx.name+'_thru']) = $event)
                    }, {
                      after: _withCtx(() => [
                        _createVNode(_component_q_btn, {
                          flat: "",
                          round: "",
                          dense: "",
                          size: "sm",
                          icon: "calendar_view_day",
                          "aria-label": _ctx.controlLabels.periodMode,
                          onClick: _ctx.toggleMode
                        }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_tooltip, null, {
                              default: _withCtx(() => [
                                _createTextVNode(_toDisplayString(_ctx.controlLabels.periodMode), 1)
                              ]),
                              _: 1
                            })
                          ]),
                          _: 1
                        }, 8, ["aria-label", "onClick"]),
                        _createVNode(_component_q_btn, {
                          flat: "",
                          round: "",
                          dense: "",
                          size: "sm",
                          icon: "clear",
                          "aria-label": _ctx.controlLabels.clear,
                          onClick: _ctx.clearAll
                        }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_tooltip, null, {
                              default: _withCtx(() => [
                                _createTextVNode(_toDisplayString(_ctx.controlLabels.clear), 1)
                              ]),
                              _: 1
                            })
                          ]),
                          _: 1
                        }, 8, ["aria-label", "onClick"])
                      ]),
                      _: 1
                    }, 8, ["name", "id", "label", "form", "type", "modelValue", "onUpdate:modelValue"])
                  ]))
                : (_openBlock(), _createElementBlock("div", {
                    key: 1,
                    class: "row"
                  }, [
                    _createVNode(_component_q_input, {
                      dense: "",
                      outlined: "",
                      "stack-label": "",
                      "hide-bottom-space": "",
                      label: _ctx.label,
                      modelValue: _ctx.fields[_ctx.name+'_pdate'],
                      "onUpdate:modelValue": $event => ((_ctx.fields[_ctx.name+'_pdate']) = $event),
                      mask: "####-##-##",
                      "fill-mask": "",
                      for: _ctx.id,
                      name: _ctx.name+'_pdate',
                      form: _ctx.form,
                      style: {"max-width":"max-content"},
                      "bg-color": _ctx.changed(_ctx.name+'_pdate')
                    }, {
                      prepend: _withCtx(() => [
                        _createVNode(_component_q_icon, {
                          name: "event",
                          size: "xs",
                          class: "cursor-pointer"
                        }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_popup_proxy, {
                              ref: "qDateProxy",
                              cover: "",
                              "transition-show": "scale",
                              "transition-hide": "scale"
                            }, {
                              default: _withCtx(() => [
                                _createVNode(_component_q_date, {
                                  modelValue: _ctx.fields[_ctx.name+'_pdate'],
                                  "onUpdate:modelValue": [$event => ((_ctx.fields[_ctx.name+'_pdate']) = $event), _ctx.hideDate],
                                  mask: "YYYY-MM-DD",
                                  "today-btn": ""
                                }, null, 8, ["modelValue", "onUpdate:modelValue"])
                              ]),
                              _: 1
                            }, 512)
                          ]),
                          _: 1
                        })
                      ]),
                      append: _withCtx(() => [
                        _createVNode(_component_q_btn, {
                          flat: "",
                          dense: "",
                          "no-caps": "",
                          size: "sm",
                          icon: "event_repeat",
                          "aria-label": _ctx.controlLabels.choosePeriod,
                          round: !_ctx.periodText,
                          label: _ctx.periodText || undefined,
                          color: _ctx.periodText ? 'primary' : 'grey-6'
                        }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_tooltip, null, {
                              default: _withCtx(() => [
                                _createTextVNode(_toDisplayString(_ctx.periodDates || _ctx.controlLabels.choosePeriod), 1)
                              ]),
                              _: 1
                            }),
                            _createVNode(_component_q_menu, { class: "m-date-period-options q-pa-sm" }, {
                              default: _withCtx(() => [
                                _createElementVNode("div", { class: "column q-gutter-y-xs" }, [
                                  _createVNode(_component_q_select, {
                                    dense: "",
                                    outlined: "",
                                    "options-dense": "",
                                    "emit-value": "",
                                    "map-options": "",
                                    "hide-bottom-space": "",
                                    modelValue: _ctx.fields[_ctx.name+'_period'],
                                    "onUpdate:modelValue": $event => ((_ctx.fields[_ctx.name+'_period']) = $event),
                                    name: _ctx.name+'_period',
                                    "bg-color": _ctx.changed(_ctx.name+'_period'),
                                    "stack-label": "",
                                    label: _ctx.controlLabels.period,
                                    options: _ctx.periodOptions,
                                    clearable: _ctx.allowEmpty,
                                    form: _ctx.form,
                                    behavior: "menu"
                                  }, null, 8, ["modelValue", "onUpdate:modelValue", "name", "bg-color", "label", "options", "clearable", "form"]),
                                  _createVNode(_component_q_select, {
                                    dense: "",
                                    outlined: "",
                                    "options-dense": "",
                                    "emit-value": "",
                                    "map-options": "",
                                    "hide-bottom-space": "",
                                    modelValue: _ctx.fields[_ctx.name+'_poffset'],
                                    "onUpdate:modelValue": $event => ((_ctx.fields[_ctx.name+'_poffset']) = $event),
                                    name: _ctx.name+'_poffset',
                                    "bg-color": _ctx.changed(_ctx.name+'_poffset'),
                                    "stack-label": "",
                                    label: _ctx.controlLabels.offset,
                                    options: _ctx.offsetOptions,
                                    clearable: _ctx.allowEmpty,
                                    form: _ctx.form,
                                    behavior: "menu"
                                  }, null, 8, ["modelValue", "onUpdate:modelValue", "name", "bg-color", "label", "options", "clearable", "form"])
                                ])
                              ]),
                              _: 1
                            })
                          ]),
                          _: 1
                        }, 8, ["aria-label", "round", "label", "color"])
                      ]),
                      after: _withCtx(() => [
                        _createVNode(_component_q_btn, {
                          flat: "",
                          round: "",
                          dense: "",
                          size: "sm",
                          icon: "date_range",
                          "aria-label": _ctx.controlLabels.rangeMode,
                          onClick: _ctx.toggleMode
                        }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_tooltip, null, {
                              default: _withCtx(() => [
                                _createTextVNode(_toDisplayString(_ctx.controlLabels.rangeMode), 1)
                              ]),
                              _: 1
                            })
                          ]),
                          _: 1
                        }, 8, ["aria-label", "onClick"]),
                        _createVNode(_component_q_btn, {
                          flat: "",
                          round: "",
                          dense: "",
                          size: "sm",
                          icon: "clear",
                          "aria-label": _ctx.controlLabels.clear,
                          onClick: _ctx.clearAll
                        }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_tooltip, null, {
                              default: _withCtx(() => [
                                _createTextVNode(_toDisplayString(_ctx.controlLabels.clear), 1)
                              ]),
                              _: 1
                            })
                          ]),
                          _: 1
                        }, 8, ["aria-label", "onClick"])
                      ]),
                      default: _withCtx(() => [
                        (_ctx.tooltip)
                          ? (_openBlock(), _createBlock(_component_q_tooltip, { key: 0 }, {
                              default: _withCtx(() => [
                                _createTextVNode(_toDisplayString(_ctx.tooltip), 1)
                              ]),
                              _: 1
                            }))
                          : _createCommentVNode("", true)
                      ]),
                      _: 1
                    }, 8, ["label", "modelValue", "onUpdate:modelValue", "for", "name", "form", "bg-color"])
                  ]))
            }
        } },
        "m-date-time": { hash: "c0bbbea5", make: function (Vue) {
            const { resolveComponent: _resolveComponent, createVNode: _createVNode, withCtx: _withCtx, withModifiers: _withModifiers, withKeys: _withKeys, renderSlot: _renderSlot, toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, mergeProps: _mergeProps, createSlots: _createSlots } = Vue

            return function render(_ctx, _cache) {
              const _component_q_date = _resolveComponent("q-date")
              const _component_q_popup_proxy = _resolveComponent("q-popup-proxy")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_time = _resolveComponent("q-time")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_input = _resolveComponent("q-input")

              return (_openBlock(), _createBlock(_component_q_input, _mergeProps({
                dense: "",
                outlined: "",
                "stack-label": "",
                "hide-bottom-space": "",
                "no-error-icon": "",
                label: _ctx.label,
                "model-value": _ctx.local,
                "onUpdate:modelValue": _ctx.onInput,
                rules: _ctx.allRules,
                mask: _ctx.inputMask,
                "fill-mask": "",
                for: _ctx.id,
                name: _ctx.name,
                form: _ctx.form,
                disable: _ctx.disable,
                size: _ctx.sizeVal,
                style: {"max-width":"max-content"},
                "bg-color": _ctx.bg
              }, _ctx.errorAttrs), _createSlots({
                after: _withCtx(() => [
                  _renderSlot(_ctx.$slots, "after")
                ]),
                default: _withCtx(() => [
                  (_ctx.tooltip)
                    ? (_openBlock(), _createBlock(_component_q_tooltip, { key: 0 }, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.tooltip), 1)
                        ]),
                        _: 1
                      }))
                    : _createCommentVNode("", true)
                ]),
                _: 2
              }, [
                (_ctx.hasDate)
                  ? {
                      name: "prepend",
                      fn: _withCtx(() => [
                        _createVNode(_component_q_btn, {
                          flat: "",
                          round: "",
                          dense: "",
                          size: "sm",
                          icon: "event",
                          disable: _ctx.disable,
                          "aria-label": _ctx.pickerLabel('Choose date for {field}'),
                          onKeydown: _withKeys(_withModifiers(() => {}, ["stop"]), ["enter"]),
                          onClick: _withModifiers(() => {}, ["stop"])
                        }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_popup_proxy, {
                              ref: "qDateProxy",
                              cover: "",
                              "transition-show": "scale",
                              "transition-hide": "scale"
                            }, {
                              default: _withCtx(() => [
                                _createVNode(_component_q_date, {
                                  "model-value": _ctx.local,
                                  "onUpdate:modelValue": _ctx.onDate,
                                  mask: _ctx.formatVal,
                                  "today-btn": ""
                                }, null, 8, ["model-value", "onUpdate:modelValue", "mask"])
                              ]),
                              _: 1
                            }, 512)
                          ]),
                          _: 1
                        }, 8, ["disable", "aria-label", "onKeydown", "onClick"])
                      ]),
                      key: "0"
                    }
                  : undefined,
                (_ctx.hasTime)
                  ? {
                      name: "append",
                      fn: _withCtx(() => [
                        _createVNode(_component_q_btn, {
                          flat: "",
                          round: "",
                          dense: "",
                          size: "sm",
                          icon: "access_time",
                          disable: _ctx.disable,
                          "aria-label": _ctx.pickerLabel('Choose time for {field}'),
                          onKeydown: _withKeys(_withModifiers(() => {}, ["stop"]), ["enter"]),
                          onClick: _withModifiers(() => {}, ["stop"])
                        }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_popup_proxy, {
                              ref: "qTimeProxy",
                              cover: "",
                              "transition-show": "scale",
                              "transition-hide": "scale"
                            }, {
                              default: _withCtx(() => [
                                _createVNode(_component_q_time, {
                                  "model-value": _ctx.local,
                                  "onUpdate:modelValue": _ctx.onTime,
                                  mask: _ctx.formatVal,
                                  format24h: "",
                                  "now-btn": ""
                                }, null, 8, ["model-value", "onUpdate:modelValue", "mask"])
                              ]),
                              _: 1
                            }, 512)
                          ]),
                          _: 1
                        }, 8, ["disable", "aria-label", "onKeydown", "onClick"])
                      ]),
                      key: "1"
                    }
                  : undefined
              ]), 1040, ["label", "model-value", "onUpdate:modelValue", "rules", "mask", "for", "name", "form", "disable", "size", "bg-color"]))
            }
        } },
        "m-diagram-zoom": { hash: "36b2b70c", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, resolveComponent: _resolveComponent, createVNode: _createVNode, resolveDirective: _resolveDirective, withDirectives: _withDirectives, withCtx: _withCtx, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, resolveDynamicComponent: _resolveDynamicComponent, createBlock: _createBlock } = Vue

            return function render(_ctx, _cache) {
              const _component_q_space = _resolveComponent("q-space")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_card_section = _resolveComponent("q-card-section")
              const _component_q_separator = _resolveComponent("q-separator")
              const _component_q_spinner = _resolveComponent("q-spinner")
              const _component_q_card = _resolveComponent("q-card")
              const _component_q_dialog = _resolveComponent("q-dialog")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_openBlock(), _createBlock(_component_q_dialog, {
                "model-value": _ctx.modelValue,
                "onUpdate:modelValue": $event => (_ctx.$emit('update:modelValue', $event)),
                onShow: _ctx.onShow,
                onHide: $event => (_ctx.shown = false),
                maximized: _ctx.$q.screen.lt.sm
              }, {
                default: _withCtx(() => [
                  _createVNode(_component_q_card, { class: "m-diagram-zoom column no-wrap" }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_card_section, { class: "row items-center no-wrap q-py-xs q-pr-xs" }, {
                        default: _withCtx(() => [
                          _createElementVNode("div", { class: "text-subtitle1 text-weight-medium ellipsis" }, _toDisplayString(_ctx.title || _ctx.label), 1),
                          _createVNode(_component_q_space),
                          _withDirectives(_createVNode(_component_q_btn, {
                            icon: "close",
                            flat: "",
                            round: "",
                            dense: "",
                            "aria-label": _ctx.closeLabel
                          }, null, 8, ["aria-label"]), [
                            [_directive_close_popup]
                          ])
                        ]),
                        _: 1
                      }),
                      _createVNode(_component_q_separator),
                      (_ctx.failed)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 0,
                            class: "col q-pa-md text-negative"
                          }, _toDisplayString(_ctx.failed), 1))
                        : (_ctx.panZoom)
                          ? (_openBlock(), _createBlock(_resolveDynamicComponent(_ctx.panZoom), {
                              key: 1,
                              ref: "layer",
                              class: "col m-diagram-zoom-frame",
                              "wheel-zoom": "",
                              controls: "",
                              "min-zoom": 0.01,
                              "max-zoom": 4
                            }, {
                              default: _withCtx(() => [
                                _createElementVNode("div", {
                                  ref: "diagram",
                                  class: "m-diagram-zoom-diagram"
                                }, null, 512)
                              ]),
                              _: 1
                            }, 512))
                          : (_openBlock(), _createElementBlock("div", {
                              key: 2,
                              class: "col flex flex-center"
                            }, [
                              _createVNode(_component_q_spinner, { size: "2em" })
                            ]))
                    ]),
                    _: 1
                  })
                ]),
                _: 1
              }, 8, ["model-value", "onUpdate:modelValue", "onShow", "onHide", "maximized"]))
            }
        } },
        "m-dialog": { hash: "83b47cd", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, resolveComponent: _resolveComponent, createVNode: _createVNode, resolveDirective: _resolveDirective, withDirectives: _withDirectives, normalizeStyle: _normalizeStyle, withCtx: _withCtx, renderSlot: _renderSlot, mergeProps: _mergeProps, openBlock: _openBlock, createBlock: _createBlock } = Vue

            return function render(_ctx, _cache) {
              const _component_q_space = _resolveComponent("q-space")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_card_section = _resolveComponent("q-card-section")
              const _component_q_separator = _resolveComponent("q-separator")
              const _component_q_card = _resolveComponent("q-card")
              const _component_q_dialog = _resolveComponent("q-dialog")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_openBlock(), _createBlock(_component_q_dialog, _mergeProps({
                "model-value": _ctx.modelValue,
                "onUpdate:modelValue": $event => (_ctx.$emit('update:modelValue', $event)),
                id: _ctx.id,
                onShow: _ctx.onShow,
                onHide: _ctx.onHide,
                maximized: _ctx.$q.screen.lt.sm,
                "transition-duration": _ctx.instant ? 0 : undefined,
                "allow-focus-outside": !!_ctx.assistBeside
              }, _ctx.besideAttrs), {
                default: _withCtx(() => [
                  _createVNode(_component_q_card, {
                    ref: "dialogCard",
                    flat: "",
                    bordered: "",
                    style: _normalizeStyle({width:((_ctx.width||760)+'px'),'max-width':(_ctx.$q.screen.lt.sm?'100vw':'90vw')})
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_card_section, {
                        ref: "dialogHeader",
                        class: "row items-center no-wrap q-py-xs q-pr-xs non-selectable",
                        style: _normalizeStyle({cursor:(_ctx.draggable?'move':'default')})
                      }, {
                        default: _withCtx(() => [
                          _createElementVNode("div", { class: "text-subtitle1 text-weight-medium ellipsis" }, _toDisplayString(_ctx.title), 1),
                          _createVNode(_component_q_space),
                          _withDirectives(_createVNode(_component_q_btn, {
                            icon: "close",
                            type: "button",
                            "aria-label": _ctx.t('Close dialog'),
                            flat: "",
                            round: "",
                            dense: ""
                          }, null, 8, ["aria-label"]), [
                            [_directive_close_popup]
                          ])
                        ]),
                        _: 1
                      }, 8, ["style"]),
                      _createVNode(_component_q_separator),
                      _createVNode(_component_q_card_section, {
                        ref: "dialogBody",
                        class: "scroll m-dialog-body",
                        style: {"max-height":"80vh"}
                      }, {
                        default: _withCtx(() => [
                          _renderSlot(_ctx.$slots, "default")
                        ]),
                        _: 3
                      }, 512)
                    ]),
                    _: 3
                  }, 8, ["style"])
                ]),
                _: 3
              }, 16, ["model-value", "onUpdate:modelValue", "id", "onShow", "onHide", "maximized", "transition-duration", "allow-focus-outside"]))
            }
        } },
        "m-display": { hash: "91b71304", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, resolveComponent: _resolveComponent, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, createTextVNode: _createTextVNode, withCtx: _withCtx, createElementBlock: _createElementBlock, renderSlot: _renderSlot } = Vue

            return function render(_ctx, _cache) {
              const _component_q_spinner = _resolveComponent("q-spinner")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_input = _resolveComponent("q-input")

              return (_ctx.labelWrapper && _ctx.textForm)
                ? (_openBlock(), _createElementBlock("dl", {
                    key: 0,
                    class: "m-field-text"
                  }, [
                    _createElementVNode("dt", {
                      class: "m-field-text-label",
                      id: _ctx.id ? _ctx.id + '_label' : undefined,
                      title: _ctx.label
                    }, _toDisplayString(_ctx.label), 9, ["id", "title"]),
                    _createElementVNode("dd", {
                      class: "m-field-text-value",
                      id: _ctx.id
                    }, [
                      _createTextVNode(_toDisplayString(_ctx.displayValue), 1),
                      (_ctx.loading)
                        ? (_openBlock(), _createBlock(_component_q_spinner, {
                            key: 0,
                            size: "1em",
                            class: "q-ml-xs"
                          }))
                        : _createCommentVNode("", true),
                      (_ctx.tooltip)
                        ? (_openBlock(), _createBlock(_component_q_tooltip, { key: 1 }, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.tooltip), 1)
                            ]),
                            _: 1
                          }))
                        : _createCommentVNode("", true)
                    ], 8, ["id"])
                  ]))
                : (_ctx.labelWrapper)
                  ? (_openBlock(), _createBlock(_component_q_input, {
                      key: 1,
                      dense: "",
                      outlined: "",
                      readonly: "",
                      "stack-label": "",
                      autogrow: "",
                      "model-value": _ctx.displayValue,
                      label: _ctx.label,
                      for: _ctx.id,
                      name: _ctx.name,
                      loading: _ctx.loading
                    }, {
                      default: _withCtx(() => [
                        (_ctx.tooltip)
                          ? (_openBlock(), _createBlock(_component_q_tooltip, { key: 0 }, {
                              default: _withCtx(() => [
                                _createTextVNode(_toDisplayString(_ctx.tooltip), 1)
                              ]),
                              _: 1
                            }))
                          : _createCommentVNode("", true)
                      ]),
                      _: 1
                    }, 8, ["model-value", "label", "for", "name", "loading"]))
                  : (_openBlock(), _createElementBlock("span", {
                      key: 2,
                      id: _ctx.id
                    }, [
                      (_ctx.tooltip)
                        ? (_openBlock(), _createBlock(_component_q_tooltip, { key: 0 }, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.tooltip), 1)
                            ]),
                            _: 1
                          }))
                        : _createCommentVNode("", true),
                      _renderSlot(_ctx.$slots, "default"),
                      _createTextVNode(_toDisplayString(_ctx.displayValue), 1)
                    ], 8, ["id"]))
            }
        } },
        "m-drop-down": { hash: "72dcac29", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, createVNode: _createVNode, renderSlot: _renderSlot, mergeProps: _mergeProps, createSlots: _createSlots } = Vue

            return function render(_ctx, _cache) {
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_select = _resolveComponent("q-select")

              return (_openBlock(), _createBlock(_component_q_select, _mergeProps({
                ref: "qSelect",
                "model-value": _ctx.modelValue,
                "onUpdate:modelValue": _ctx.handleInput,
                dense: "",
                outlined: "",
                "options-dense": "",
                "use-input": "",
                "use-chips": _ctx.multiple,
                name: _ctx.name,
                for: _ctx.id,
                form: _ctx.form,
                "input-debounce": _ctx.serverSearch ? _ctx.serverDelay : 100,
                onFilter: _ctx.filterFn,
                clearable: _ctx.allowEmpty||_ctx.multiple,
                disable: _ctx.disable,
                multiple: _ctx.multiple,
                "emit-value": !_ctx.onSelectGoTo,
                "map-options": "",
                behavior: "menu",
                "new-value-mode": _ctx.combo ? 'add-unique' : undefined,
                rules: [val => (_ctx.required ? _ctx.hasValue(val) : (_ctx.allowEmpty||_ctx.multiple||_ctx.combo||val===''||(val&&val.length)))||_ctx.t('Please select an option')],
                "stack-label": "",
                "hide-bottom-space": "",
                "no-error-icon": "",
                label: _ctx.label || undefined,
                loading: _ctx.loading,
                "bg-color": _ctx.bg,
                options: _ctx.curOptions
              }, _ctx.errorAttrs), _createSlots({
                "no-option": _withCtx(() => [
                  _createVNode(_component_q_item, null, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_item_section, { class: "text-grey" }, {
                        default: _withCtx(() => [
                          _createTextVNode("No results")
                        ]),
                        _: 1
                      })
                    ]),
                    _: 1
                  })
                ]),
                default: _withCtx(() => [
                  (_ctx.tooltip)
                    ? (_openBlock(), _createBlock(_component_q_tooltip, { key: 0 }, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.tooltip), 1)
                        ]),
                        _: 1
                      }))
                    : _createCommentVNode("", true)
                ]),
                _: 2
              }, [
                (_ctx.$slots.after)
                  ? {
                      name: "after",
                      fn: _withCtx(() => [
                        _renderSlot(_ctx.$slots, "after")
                      ]),
                      key: "0"
                    }
                  : undefined
              ]), 1040, ["model-value", "onUpdate:modelValue", "use-chips", "name", "for", "form", "input-debounce", "onFilter", "clearable", "disable", "multiple", "emit-value", "new-value-mode", "rules", "label", "loading", "bg-color", "options"]))
            }
        } },
        "m-dynamic-container": { hash: "70ca5338", make: function (Vue) {
            const { resolveDynamicComponent: _resolveDynamicComponent, openBlock: _openBlock, createBlock: _createBlock } = Vue

            return function render(_ctx, _cache) {
              return (_openBlock(), _createBlock(_resolveDynamicComponent(_ctx.curComponent), { ref: "screen" }, null, 512))
            }
        } },
        "m-dynamic-dialog": { hash: "7f4473b0", make: function (Vue) {
            const { toDisplayString: _toDisplayString, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, resolveComponent: _resolveComponent, normalizeClass: _normalizeClass, withCtx: _withCtx, createVNode: _createVNode, resolveDynamicComponent: _resolveDynamicComponent, createBlock: _createBlock } = Vue

            return function render(_ctx, _cache) {
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_m_dialog = _resolveComponent("m-dialog")

              return (_openBlock(), _createElementBlock("span", null, [
                _createVNode(_component_q_btn, {
                  dense: "",
                  unelevated: "",
                  "no-caps": "",
                  icon: _ctx.buttonIcon,
                  label: _ctx.buttonText,
                  class: _normalizeClass(_ctx.moqui.tonalClass(_ctx.color, _ctx.buttonClass)),
                  onClick: $event => (_ctx.isShown = true),
                  "data-dialog-id": _ctx.id || undefined,
                  "data-shortcut": _ctx.shortcut || undefined,
                  "aria-keyshortcuts": _ctx.shortcut ? _ctx.moqui.keymap.shortcutAria(_ctx.shortcut) : undefined
                }, {
                  default: _withCtx(() => [
                    (_ctx.shortcut)
                      ? (_openBlock(), _createElementBlock("span", {
                          key: 0,
                          class: "m-kbd m-shortcut",
                          "aria-hidden": "true"
                        }, _toDisplayString(_ctx.shortcut), 1))
                      : _createCommentVNode("", true)
                  ]),
                  _: 1
                }, 8, ["icon", "label", "class", "onClick", "data-dialog-id", "data-shortcut", "aria-keyshortcuts"]),
                _createVNode(_component_m_dialog, {
                  ref: "dialog",
                  modelValue: _ctx.isShown,
                  "onUpdate:modelValue": $event => ((_ctx.isShown) = $event),
                  id: _ctx.id,
                  title: _ctx.title,
                  color: _ctx.color,
                  width: _ctx.width,
                  instant: _ctx.reopened
                }, {
                  default: _withCtx(() => [
                    (_openBlock(), _createBlock(_resolveDynamicComponent(_ctx.curComponent)))
                  ]),
                  _: 1
                }, 8, ["modelValue", "onUpdate:modelValue", "id", "title", "color", "width", "instant"])
              ]))
            }
        } },
        "m-editable": { hash: "49667c8e", make: function (Vue) {
            const { toDisplayString: _toDisplayString, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, resolveComponent: _resolveComponent, createBlock: _createBlock, createVNode: _createVNode, withKeys: _withKeys, withCtx: _withCtx, resolveDynamicComponent: _resolveDynamicComponent, normalizeClass: _normalizeClass } = Vue

            return function render(_ctx, _cache) {
              const _component_q_select = _resolveComponent("q-select")
              const _component_q_date = _resolveComponent("q-date")
              const _component_q_time = _resolveComponent("q-time")
              const _component_q_input = _resolveComponent("q-input")
              const _component_q_popup_edit = _resolveComponent("q-popup-edit")

              return (_openBlock(), _createBlock(_resolveDynamicComponent(_ctx.labelType), {
                id: _ctx.id,
                class: _normalizeClass(["editable-label cursor-pointer", {'m-editable-empty': _ctx.isEmpty}]),
                title: _ctx.tooltip
              }, {
                default: _withCtx(() => [
                  (_ctx.isEmpty)
                    ? (_openBlock(), _createElementBlock("span", {
                        key: 0,
                        class: "m-muted m-editable-placeholder",
                        textContent: _toDisplayString(_ctx.placeholder || _ctx.tooltip)
                      }, null, 8, ["textContent"]))
                    : (_openBlock(), _createElementBlock("span", {
                        key: 1,
                        innerHTML: _ctx.shown
                      }, null, 8, ["innerHTML"])),
                  _createVNode(_component_q_popup_edit, {
                    modelValue: _ctx.editValue,
                    "onUpdate:modelValue": $event => ((_ctx.editValue) = $event),
                    buttons: "",
                    "label-set": _ctx.submit,
                    "label-cancel": _ctx.cancel,
                    onBeforeShow: _ctx.beforeShow,
                    onSave: _ctx.save
                  }, {
                    default: _withCtx((scope) => [
                      (_ctx.widgetType === 'select')
                        ? (_openBlock(), _createBlock(_component_q_select, {
                            key: 0,
                            modelValue: scope.value,
                            "onUpdate:modelValue": $event => ((scope.value) = $event),
                            options: _ctx.selectOptions,
                            "emit-value": "",
                            "map-options": "",
                            dense: "",
                            outlined: "",
                            "options-dense": "",
                            autofocus: "",
                            loading: _ctx.saving || _ctx.loadingOptions,
                            class: "m-editable-select"
                          }, null, 8, ["modelValue", "onUpdate:modelValue", "options", "loading"]))
                        : (_ctx.isDate)
                          ? (_openBlock(), _createElementBlock("div", {
                              key: 1,
                              class: "row no-wrap q-gutter-sm m-editable-date"
                            }, [
                              _createVNode(_component_q_date, {
                                modelValue: scope.value,
                                "onUpdate:modelValue": $event => ((scope.value) = $event),
                                mask: _ctx.dateMask,
                                minimal: "",
                                flat: ""
                              }, null, 8, ["modelValue", "onUpdate:modelValue", "mask"]),
                              (_ctx.widgetType === 'date-time')
                                ? (_openBlock(), _createBlock(_component_q_time, {
                                    key: 0,
                                    modelValue: scope.value,
                                    "onUpdate:modelValue": $event => ((scope.value) = $event),
                                    mask: _ctx.dateMask,
                                    format24h: "",
                                    flat: ""
                                  }, null, 8, ["modelValue", "onUpdate:modelValue", "mask"]))
                                : _createCommentVNode("", true)
                            ]))
                          : (_openBlock(), _createBlock(_component_q_input, {
                              key: 2,
                              modelValue: scope.value,
                              "onUpdate:modelValue": $event => ((scope.value) = $event),
                              dense: "",
                              autofocus: "",
                              type: _ctx.widgetType === 'textarea' ? 'textarea' : 'text',
                              loading: _ctx.saving,
                              onKeyup: _withKeys($event => (_ctx.widgetType === 'textarea' ? null : scope.set()), ["enter"])
                            }, null, 8, ["modelValue", "onUpdate:modelValue", "type", "loading", "onKeyup"]))
                    ]),
                    _: 1
                  }, 8, ["modelValue", "onUpdate:modelValue", "label-set", "label-cancel", "onBeforeShow", "onSave"])
                ]),
                _: 1
              }, 8, ["id", "class", "title"]))
            }
        } },
        "m-elapsed": { hash: "86a2aa", make: function (Vue) {
            const { toDisplayString: _toDisplayString, openBlock: _openBlock, createElementBlock: _createElementBlock } = Vue

            return function render(_ctx, _cache) {
              return (_openBlock(), _createElementBlock("span", { class: "m-elapsed" }, _toDisplayString(_ctx.text), 1))
            }
        } },
        "m-emoji-picker": { hash: "d360e538", make: function (Vue) {
            const { resolveComponent: _resolveComponent, createVNode: _createVNode, withModifiers: _withModifiers, withKeys: _withKeys, withCtx: _withCtx, renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, normalizeClass: _normalizeClass, createBlock: _createBlock, createCommentVNode: _createCommentVNode, createElementVNode: _createElementVNode } = Vue

            return function render(_ctx, _cache) {
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_input = _resolveComponent("q-input")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_spinner = _resolveComponent("q-spinner")

              return (_openBlock(), _createElementBlock("div", { class: "m-emoji-picker column no-wrap" }, [
                _createVNode(_component_q_input, {
                  modelValue: _ctx.query,
                  "onUpdate:modelValue": $event => ((_ctx.query) = $event),
                  dense: "",
                  outlined: "",
                  clearable: "",
                  type: "search",
                  class: "q-ma-sm m-emoji-search",
                  placeholder: _ctx.t('Search emoji'),
                  "aria-label": _ctx.t('Search emoji'),
                  onKeydown: _withKeys(_withModifiers(_ctx.first, ["prevent"]), ["enter"])
                }, {
                  prepend: _withCtx(() => [
                    _createVNode(_component_q_icon, {
                      name: "sym_o_search",
                      size: "18px"
                    })
                  ]),
                  _: 1
                }, 8, ["modelValue", "onUpdate:modelValue", "placeholder", "aria-label", "onKeydown"]),
                (!_ctx.searching)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 0,
                      class: "row no-wrap q-px-xs m-emoji-tabs",
                      role: "tablist",
                      "aria-label": _ctx.t('Emoji groups'),
                      onKeydown: _ctx.tabKey
                    }, [
                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.tabs, (tab) => {
                        return (_openBlock(), _createBlock(_component_q_btn, {
                          key: tab.slug,
                          flat: "",
                          dense: "",
                          round: "",
                          size: "sm",
                          role: "tab",
                          icon: tab.icon,
                          "aria-label": tab.label,
                          id: _ctx.uid + '-tab-' + tab.slug,
                          "aria-controls": _ctx.uid + '-panel',
                          tabindex: tab.slug === _ctx.current ? 0 : -1,
                          "aria-selected": tab.slug === _ctx.current ? 'true' : 'false',
                          class: _normalizeClass(tab.slug === _ctx.current ? 'text-primary m-emoji-tab-on' : 'm-muted'),
                          "data-group": tab.slug,
                          onClick: $event => (_ctx.show(tab.slug))
                        }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_tooltip, null, {
                              default: _withCtx(() => [
                                _createTextVNode(_toDisplayString(tab.label), 1)
                              ]),
                              _: 2
                            }, 1024)
                          ]),
                          _: 2
                        }, 1032, ["icon", "aria-label", "id", "aria-controls", "tabindex", "aria-selected", "class", "data-group", "onClick"]))
                      }), 128))
                    ], 40, ["aria-label", "onKeydown"]))
                  : _createCommentVNode("", true),
                _createElementVNode("div", {
                  ref: "grid",
                  class: "scroll m-emoji-grid",
                  id: _ctx.uid + '-panel',
                  role: _ctx.searching ? 'region' : 'tabpanel',
                  "aria-labelledby": _ctx.searching ? undefined : _ctx.uid + '-tab-' + _ctx.current,
                  "aria-label": _ctx.searching ? _ctx.heading : undefined
                }, [
                  (!_ctx.loaded)
                    ? (_openBlock(), _createElementBlock("div", {
                        key: 0,
                        class: "row justify-center q-pa-md"
                      }, [
                        _createVNode(_component_q_spinner, { size: "24px" })
                      ]))
                    : (_ctx.failed && !_ctx.shown.length)
                      ? (_openBlock(), _createElementBlock("div", {
                          key: 1,
                          class: "text-caption m-muted q-pa-sm"
                        }, _toDisplayString(_ctx.t('The emoji did not load')), 1))
                      : (_openBlock(), _createElementBlock(_Fragment, { key: 2 }, [
                          _createElementVNode("div", { class: "text-caption m-muted q-px-sm m-emoji-heading" }, _toDisplayString(_ctx.heading), 1),
                          _createElementVNode("div", {
                            class: "row q-px-xs",
                            role: "group",
                            "aria-label": _ctx.heading,
                            onKeydown: _ctx.gridKey
                          }, [
                            (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.shown, (one, index) => {
                              return (_openBlock(), _createElementBlock("button", {
                                key: one[0],
                                type: "button",
                                class: "m-emoji-cell",
                                title: one[1],
                                "aria-label": one[1],
                                tabindex: index === _ctx.activeIndex ? 0 : -1,
                                "data-emoji": one[0],
                                onFocus: $event => (_ctx.active = index),
                                onClick: $event => (_ctx.pick(one[0]))
                              }, _toDisplayString(one[0]), 41, ["title", "aria-label", "tabindex", "data-emoji", "onFocus", "onClick"]))
                            }), 128))
                          ], 40, ["aria-label", "onKeydown"]),
                          (_ctx.searching && !_ctx.shown.length)
                            ? (_openBlock(), _createElementBlock("div", {
                                key: 0,
                                class: "text-caption m-muted q-pa-sm m-emoji-none"
                              }, _toDisplayString(_ctx.t('No emoji match')), 1))
                            : _createCommentVNode("", true)
                        ], 64))
                ], 8, ["id", "role", "aria-labelledby", "aria-label"])
              ]))
            }
        } },
        "m-ext-actions": { hash: "4d9b8ce6", make: function (Vue) {
            const { renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, resolveComponent: _resolveComponent, createBlock: _createBlock, createCommentVNode: _createCommentVNode, createVNode: _createVNode, withCtx: _withCtx, toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, resolveDirective: _resolveDirective, withDirectives: _withDirectives } = Vue

            return function render(_ctx, _cache) {
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_ctx.as === 'buttons')
                ? (_openBlock(true), _createElementBlock(_Fragment, { key: 0 }, _renderList(_ctx.visible, (action) => {
                    return (_openBlock(), _createBlock(_component_q_btn, {
                      key: action.name,
                      "data-ext-action": action.name,
                      dense: "",
                      flat: "",
                      "no-caps": "",
                      icon: action.icon || undefined,
                      label: action.label,
                      onClick: $event => (_ctx.run(action))
                    }, null, 8, ["data-ext-action", "icon", "label", "onClick"]))
                  }), 128))
                : (_openBlock(true), _createElementBlock(_Fragment, { key: 1 }, _renderList(_ctx.visible, (action) => {
                    return _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                      key: action.name,
                      "data-ext-action": action.name,
                      clickable: "",
                      onClick: $event => (_ctx.run(action))
                    }, {
                      default: _withCtx(() => [
                        (action.icon)
                          ? (_openBlock(), _createBlock(_component_q_item_section, {
                              key: 0,
                              avatar: ""
                            }, {
                              default: _withCtx(() => [
                                _createVNode(_component_q_icon, {
                                  name: action.icon
                                }, null, 8, ["name"])
                              ]),
                              _: 2
                            }, 1024))
                          : _createCommentVNode("", true),
                        _createVNode(_component_q_item_section, null, {
                          default: _withCtx(() => [
                            _createTextVNode(_toDisplayString(action.label), 1)
                          ]),
                          _: 2
                        }, 1024)
                      ]),
                      _: 2
                    }, 1032, ["data-ext-action", "onClick"])), [
                      [_directive_close_popup]
                    ])
                  }), 128))
            }
        } },
        "m-ext-panel": { hash: "9bcc7da4", make: function (Vue) {
            const { renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, resolveComponent: _resolveComponent, createVNode: _createVNode } = Vue

            return function render(_ctx, _cache) {
              const _component_m_dynamic_container = _resolveComponent("m-dynamic-container")

              return (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.visible, (entry) => {
                return (_openBlock(), _createElementBlock("div", {
                  key: entry.panel.name + entry.url,
                  class: "m-ext-panel",
                  "data-ext-panel": entry.panel.name
                }, [
                  _createVNode(_component_m_dynamic_container, {
                    id: 'm-ext-panel-' + entry.panel.name,
                    url: entry.url
                  }, null, 8, ["id", "url"])
                ], 8, ["data-ext-panel"]))
              }), 128))
            }
        } },
        "m-field": { hash: "c39a8ad4", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, renderSlot: _renderSlot, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, resolveComponent: _resolveComponent, mergeProps: _mergeProps, withCtx: _withCtx, createBlock: _createBlock } = Vue

            return function render(_ctx, _cache) {
              const _component_q_field = _resolveComponent("q-field")

              return (_ctx.textForm)
                ? (_openBlock(), _createElementBlock("dl", {
                    key: 0,
                    class: "m-field-text"
                  }, [
                    _createElementVNode("dt", {
                      class: "m-field-text-label",
                      title: _ctx.label
                    }, _toDisplayString(_ctx.label), 9, ["title"]),
                    _createElementVNode("dd", { class: "m-field-text-value" }, [
                      _renderSlot(_ctx.$slots, "default")
                    ])
                  ]))
                : (_openBlock(), _createBlock(_component_q_field, _mergeProps({
                    key: 1,
                    dense: "",
                    outlined: !_ctx.borderless,
                    borderless: _ctx.borderless,
                    "stack-label": "",
                    "hide-bottom-space": "",
                    label: _ctx.label,
                    "bg-color": _ctx.bgColor,
                    disable: _ctx.disable
                  }, _ctx.$attrs, { "model-value": 1 }), {
                    control: _withCtx(() => [
                      _renderSlot(_ctx.$slots, "default")
                    ]),
                    _: 3
                  }, 16, ["outlined", "borderless", "label", "bg-color", "disable"]))
            }
        } },
        "m-file": { hash: "4423bd8", make: function (Vue) {
            const { resolveComponent: _resolveComponent, createVNode: _createVNode, toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, withCtx: _withCtx, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, mergeProps: _mergeProps } = Vue

            return function render(_ctx, _cache) {
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_file = _resolveComponent("q-file")

              return (_openBlock(), _createBlock(_component_q_file, _mergeProps({
                dense: "",
                outlined: "",
                "stack-label": "",
                "hide-bottom-space": "",
                "no-error-icon": "",
                "use-chips": _ctx.multiple,
                counter: _ctx.multiple,
                label: _ctx.label,
                "model-value": _ctx.modelValue,
                "onUpdate:modelValue": $event => (_ctx.$emit('update:modelValue', $event)),
                name: _ctx.name,
                for: _ctx.id,
                size: _ctx.size,
                multiple: _ctx.multiple,
                accept: _ctx.accept,
                form: _ctx.form,
                disable: _ctx.disable,
                "bg-color": _ctx.bg
              }, _ctx.errorAttrs), {
                append: _withCtx(() => [
                  _createVNode(_component_q_icon, {
                    name: "attach_file",
                    size: "xs"
                  })
                ]),
                default: _withCtx(() => [
                  (_ctx.tooltip)
                    ? (_openBlock(), _createBlock(_component_q_tooltip, { key: 0 }, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.tooltip), 1)
                        ]),
                        _: 1
                      }))
                    : _createCommentVNode("", true)
                ]),
                _: 1
              }, 16, ["use-chips", "counter", "label", "model-value", "onUpdate:modelValue", "name", "for", "size", "multiple", "accept", "form", "disable", "bg-color"]))
            }
        } },
        "m-float": { hash: "95b68d95", make: function (Vue) {
            const { normalizeClass: _normalizeClass, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, resolveComponent: _resolveComponent, createBlock: _createBlock, toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, createTextVNode: _createTextVNode, withCtx: _withCtx, renderList: _renderList, Fragment: _Fragment, createVNode: _createVNode, normalizeStyle: _normalizeStyle } = Vue

            return function render(_ctx, _cache) {
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_badge = _resolveComponent("q-badge")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_btn = _resolveComponent("q-btn")

              return (_openBlock(), _createElementBlock("section", {
                class: _normalizeClass(["m-float column no-wrap", {'m-float--top': _ctx.top, 'm-float--max': _ctx.float.maximized, 'm-float--hidden': !_ctx.shown}]),
                style: _normalizeStyle(_ctx.frame),
                "aria-hidden": _ctx.shown ? undefined : 'true',
                role: "dialog",
                "aria-modal": "false",
                "aria-label": _ctx.title,
                id: _ctx.domId,
                "data-float-kind": _ctx.float.kind,
                "data-float-key": _ctx.float.key,
                onPointerdownCapture: _ctx.raise
              }, [
                _createElementVNode("div", {
                  class: "m-float-bar row items-center no-wrap",
                  tabindex: "0",
                  role: "group",
                  "aria-label": _ctx.title + ': ' + _ctx.labels.moveKeys,
                  "data-float-bar": "",
                  onPointerdown: _ctx.startMove,
                  onDblclick: _ctx.toggleMax,
                  onKeydown: _ctx.onBarKey
                }, [
                  (_ctx.dot)
                    ? (_openBlock(), _createElementBlock("span", {
                        key: 0,
                        class: _normalizeClass(["m-float-dot", 'bg-' + _ctx.dot]),
                        "aria-hidden": "true"
                      }, null, 2))
                    : (_openBlock(), _createBlock(_component_q_icon, {
                        key: 1,
                        name: _ctx.icon,
                        size: "18px",
                        class: "m-float-icon",
                        "aria-hidden": "true"
                      }, null, 8, ["name"])),
                  _createElementVNode("div", { class: "col ellipsis m-float-title" }, _toDisplayString(_ctx.title), 1),
                  (_ctx.badge)
                    ? (_openBlock(), _createBlock(_component_q_badge, {
                        key: 2,
                        color: "negative",
                        rounded: "",
                        class: "q-mx-xs",
                        "data-float-badge": ""
                      }, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.badge), 1)
                        ]),
                        _: 1
                      }))
                    : _createCommentVNode("", true),
                  (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.actions, (action) => {
                    return (_openBlock(), _createBlock(_component_q_btn, {
                      key: action.label,
                      flat: "",
                      round: "",
                      dense: "",
                      size: "sm",
                      icon: action.icon,
                      "aria-label": action.label,
                      "data-float-action": action.id || action.label,
                      onClick: $event => (_ctx.act(action))
                    }, {
                      default: _withCtx(() => [
                        _createVNode(_component_q_tooltip, null, {
                          default: _withCtx(() => [
                            _createTextVNode(_toDisplayString(action.label), 1)
                          ]),
                          _: 2
                        }, 1024)
                      ]),
                      _: 2
                    }, 1032, ["icon", "aria-label", "data-float-action", "onClick"]))
                  }), 128)),
                  _createVNode(_component_q_btn, {
                    flat: "",
                    round: "",
                    dense: "",
                    size: "sm",
                    icon: "sym_o_minimize",
                    "aria-label": _ctx.labels.minimize,
                    "data-float-action": "minimize",
                    onClick: _ctx.minimize
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_tooltip, null, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.labels.minimize), 1)
                        ]),
                        _: 1
                      })
                    ]),
                    _: 1
                  }, 8, ["aria-label", "onClick"]),
                  _createVNode(_component_q_btn, {
                    flat: "",
                    round: "",
                    dense: "",
                    size: "sm",
                    icon: _ctx.float.maximized ? 'sym_o_close_fullscreen' : 'sym_o_open_in_full',
                    "aria-label": _ctx.float.maximized ? _ctx.labels.restore : _ctx.labels.maximize,
                    "data-float-action": "maximize",
                    onClick: _ctx.toggleMax
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_tooltip, null, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.float.maximized ? _ctx.labels.restore : _ctx.labels.maximize), 1)
                        ]),
                        _: 1
                      })
                    ]),
                    _: 1
                  }, 8, ["icon", "aria-label", "onClick"]),
                  _createVNode(_component_q_btn, {
                    flat: "",
                    round: "",
                    dense: "",
                    size: "sm",
                    icon: "sym_o_dock_to_right",
                    "aria-label": _ctx.labels.dock,
                    "data-float-action": "dock",
                    onClick: _ctx.dock
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_tooltip, null, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.labels.dock), 1)
                        ]),
                        _: 1
                      })
                    ]),
                    _: 1
                  }, 8, ["aria-label", "onClick"]),
                  _createVNode(_component_q_btn, {
                    flat: "",
                    round: "",
                    dense: "",
                    size: "sm",
                    icon: "sym_o_close",
                    "aria-label": _ctx.labels.close,
                    "data-float-action": "close",
                    onClick: _ctx.close
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_tooltip, null, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.labels.close), 1)
                        ]),
                        _: 1
                      })
                    ]),
                    _: 1
                  }, 8, ["aria-label", "onClick"])
                ], 40, ["aria-label", "onPointerdown", "onDblclick", "onKeydown"]),
                _createElementVNode("div", {
                  class: "m-float-body",
                  id: _ctx.bodyId,
                  "data-float-body": ""
                }, null, 8, ["id"]),
                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.edges, (edge) => {
                  return (_openBlock(), _createElementBlock("div", {
                    key: edge,
                    class: _normalizeClass(["m-float-grip", 'm-float-grip--' + edge]),
                    "data-float-grip": edge,
                    "aria-hidden": "true",
                    onPointerdown: $event => (_ctx.startResize(edge, $event))
                  }, null, 42, ["data-float-grip", "onPointerdown"]))
                }), 128))
              ], 46, ["aria-hidden", "aria-label", "id", "data-float-kind", "data-float-key", "onPointerdownCapture"]))
            }
        } },
        "m-float-layer": { hash: "cd5dd80e", make: function (Vue) {
            const { renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, resolveComponent: _resolveComponent, createBlock: _createBlock, toDisplayString: _toDisplayString, createCommentVNode: _createCommentVNode, normalizeClass: _normalizeClass, normalizeStyle: _normalizeStyle, createTextVNode: _createTextVNode, withCtx: _withCtx, createVNode: _createVNode, resolveDirective: _resolveDirective, withDirectives: _withDirectives, createElementVNode: _createElementVNode } = Vue

            return function render(_ctx, _cache) {
              const _component_m_float = _resolveComponent("m-float")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_separator = _resolveComponent("q-separator")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_menu = _resolveComponent("q-menu")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_badge = _resolveComponent("q-badge")
              const _component_q_chip = _resolveComponent("q-chip")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_ctx.s.floats.length)
                ? (_openBlock(), _createElementBlock("div", {
                    key: 0,
                    class: _normalizeClass(["m-float-layer", {'m-float-layer--over-modal': !!_ctx.over}]),
                    "data-float-layer": "",
                    "data-float-over": _ctx.over || undefined
                  }, [
                    (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.s.floats, (f) => {
                      return (_openBlock(), _createBlock(_component_m_float, {
                        key: f.id,
                        float: f
                      }, null, 8, ["float"]))
                    }), 128)),
                    (_ctx.s.snap)
                      ? (_openBlock(), _createElementBlock("div", {
                          key: 0,
                          class: _normalizeClass(["m-float-snap", {'m-float-snap--home': _ctx.s.snap.zone === 'home'}]),
                          style: _normalizeStyle(_ctx.rectStyle(_ctx.s.snap.rect)),
                          "aria-hidden": "true",
                          "data-float-snap": "",
                          "data-float-snap-zone": _ctx.s.snap.zone
                        }, [
                          (_ctx.s.snap.zone === 'home')
                            ? (_openBlock(), _createElementBlock("span", {
                                key: 0,
                                class: "m-float-snap-label"
                              }, _toDisplayString(_ctx.labels.dock), 1))
                            : _createCommentVNode("", true)
                        ], 14, ["data-float-snap-zone"]))
                      : _createCommentVNode("", true),
                    (_ctx.anyShown)
                      ? (_openBlock(), _createElementBlock("div", {
                          key: 1,
                          class: "m-float-strip row items-center no-wrap",
                          role: "toolbar",
                          "aria-label": _ctx.labels.windows
                        }, [
                          _createVNode(_component_q_btn, {
                            flat: "",
                            round: "",
                            dense: "",
                            size: "sm",
                            icon: "sym_o_view_quilt",
                            id: "m-float-arrange",
                            class: "m-float-strip-btn",
                            "aria-label": _ctx.labels.arrange
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_tooltip, null, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.labels.arrange), 1)
                                ]),
                                _: 1
                              }),
                              _createVNode(_component_q_menu, {
                                anchor: "top left",
                                self: "bottom left"
                              }, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_list, {
                                    dense: "",
                                    style: {"min-width":"200px"}
                                  }, {
                                    default: _withCtx(() => [
                                      _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                        clickable: "",
                                        "data-float-arrange": "tile",
                                        onClick: $event => (_ctx.arrange('tile'))
                                      }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_item_section, { avatar: "" }, {
                                            default: _withCtx(() => [
                                              _createVNode(_component_q_icon, { name: "sym_o_grid_view" })
                                            ]),
                                            _: 1
                                          }),
                                          _createVNode(_component_q_item_section, null, {
                                            default: _withCtx(() => [
                                              _createTextVNode(_toDisplayString(_ctx.labels.tile), 1)
                                            ]),
                                            _: 1
                                          })
                                        ]),
                                        _: 1
                                      }, 8, ["onClick"])), [
                                        [_directive_close_popup]
                                      ]),
                                      _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                        clickable: "",
                                        "data-float-arrange": "cascade",
                                        onClick: $event => (_ctx.arrange('cascade'))
                                      }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_item_section, { avatar: "" }, {
                                            default: _withCtx(() => [
                                              _createVNode(_component_q_icon, { name: "sym_o_stacks" })
                                            ]),
                                            _: 1
                                          }),
                                          _createVNode(_component_q_item_section, null, {
                                            default: _withCtx(() => [
                                              _createTextVNode(_toDisplayString(_ctx.labels.cascade), 1)
                                            ]),
                                            _: 1
                                          })
                                        ]),
                                        _: 1
                                      }, 8, ["onClick"])), [
                                        [_directive_close_popup]
                                      ]),
                                      _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                        clickable: "",
                                        "data-float-arrange": "column",
                                        onClick: $event => (_ctx.arrange('column'))
                                      }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_item_section, { avatar: "" }, {
                                            default: _withCtx(() => [
                                              _createVNode(_component_q_icon, { name: "sym_o_view_column" })
                                            ]),
                                            _: 1
                                          }),
                                          _createVNode(_component_q_item_section, null, {
                                            default: _withCtx(() => [
                                              _createTextVNode(_toDisplayString(_ctx.labels.column), 1)
                                            ]),
                                            _: 1
                                          })
                                        ]),
                                        _: 1
                                      }, 8, ["onClick"])), [
                                        [_directive_close_popup]
                                      ]),
                                      _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                        clickable: "",
                                        "data-float-arrange": "minimizeAll",
                                        onClick: $event => (_ctx.arrange('minimizeAll'))
                                      }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_item_section, { avatar: "" }, {
                                            default: _withCtx(() => [
                                              _createVNode(_component_q_icon, { name: "sym_o_minimize" })
                                            ]),
                                            _: 1
                                          }),
                                          _createVNode(_component_q_item_section, null, {
                                            default: _withCtx(() => [
                                              _createTextVNode(_toDisplayString(_ctx.labels.minimizeAll), 1)
                                            ]),
                                            _: 1
                                          })
                                        ]),
                                        _: 1
                                      }, 8, ["onClick"])), [
                                        [_directive_close_popup]
                                      ]),
                                      (_ctx.gatherKinds.length)
                                        ? (_openBlock(), _createElementBlock(_Fragment, { key: 0 }, [
                                            _createVNode(_component_q_separator),
                                            (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.gatherKinds, (one) => {
                                              return _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                                key: one.kind,
                                                clickable: "",
                                                "data-float-arrange": 'gather-' + one.kind,
                                                onClick: $event => (_ctx.arrange('gather', one.kind))
                                              }, {
                                                default: _withCtx(() => [
                                                  _createVNode(_component_q_item_section, { avatar: "" }, {
                                                    default: _withCtx(() => [
                                                      _createVNode(_component_q_icon, { name: "sym_o_dock_to_right" })
                                                    ]),
                                                    _: 1
                                                  }),
                                                  _createVNode(_component_q_item_section, null, {
                                                    default: _withCtx(() => [
                                                      _createTextVNode(_toDisplayString(one.label), 1)
                                                    ]),
                                                    _: 2
                                                  }, 1024)
                                                ]),
                                                _: 2
                                              }, 1032, ["data-float-arrange", "onClick"])), [
                                                [_directive_close_popup]
                                              ])
                                            }), 128))
                                          ], 64))
                                        : _createCommentVNode("", true)
                                    ]),
                                    _: 1
                                  })
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["aria-label"]),
                          (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.chips, (f) => {
                            return (_openBlock(), _createBlock(_component_q_chip, {
                              key: f.id,
                              clickable: "",
                              dense: "",
                              square: "",
                              icon: _ctx.iconOf(f),
                              class: "m-float-chip",
                              "data-float-chip": f.id,
                              "aria-label": _ctx.labels.show + ' ' + _ctx.titleOf(f),
                              onClick: $event => (_ctx.restore(f.id))
                            }, {
                              default: _withCtx(() => [
                                _createElementVNode("span", { class: "ellipsis" }, _toDisplayString(_ctx.titleOf(f)), 1),
                                (_ctx.badgeOf(f))
                                  ? (_openBlock(), _createBlock(_component_q_badge, {
                                      key: 0,
                                      color: "negative",
                                      rounded: "",
                                      class: "q-ml-xs"
                                    }, {
                                      default: _withCtx(() => [
                                        _createTextVNode(_toDisplayString(_ctx.badgeOf(f)), 1)
                                      ]),
                                      _: 2
                                    }, 1024))
                                  : _createCommentVNode("", true)
                              ]),
                              _: 2
                            }, 1032, ["icon", "data-float-chip", "aria-label", "onClick"]))
                          }), 128))
                        ], 8, ["aria-label"]))
                      : _createCommentVNode("", true)
                  ], 10, ["data-float-over"]))
                : _createCommentVNode("", true)
            }
        } },
        "m-float-screen": { hash: "4147757f", make: function (Vue) {
            const { resolveComponent: _resolveComponent, createVNode: _createVNode, openBlock: _openBlock, createElementBlock: _createElementBlock } = Vue

            return function render(_ctx, _cache) {
              const _component_m_dynamic_container = _resolveComponent("m-dynamic-container")

              return (_openBlock(), _createElementBlock("div", {
                class: "m-float-screen col scroll q-pa-sm",
                "data-float-screen": _ctx.url
              }, [
                _createVNode(_component_m_dynamic_container, {
                  id: _ctx.containerId,
                  url: _ctx.url
                }, null, 8, ["id", "url"])
              ], 8, ["data-float-screen"]))
            }
        } },
        "m-float-screens": { hash: "1c7fb753", make: function (Vue) {
            const { renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, resolveComponent: _resolveComponent, createVNode: _createVNode, Teleport: _Teleport, createBlock: _createBlock } = Vue

            return function render(_ctx, _cache) {
              const _component_m_float_screen = _resolveComponent("m-float-screen")

              return (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.shown, (f) => {
                return (_openBlock(), _createBlock(_Teleport, {
                  key: f.id,
                  to: _ctx.s.ready[f.id] ? '#' + _ctx.bodyIdOf(f.id) : 'body',
                  disabled: !_ctx.s.ready[f.id]
                }, [
                  _createVNode(_component_m_float_screen, {
                    url: f.key,
                    panel: f.data && f.data.recordPanel ? f.data.recordPanel : null
                  }, null, 8, ["url", "panel"])
                ], 8, ["to", "disabled"]))
              }), 128))
            }
        } },
        "m-form": { hash: "8ee42ca5", make: function (Vue) {
            const { renderSlot: _renderSlot, createElementVNode: _createElementVNode, resolveComponent: _resolveComponent, withModifiers: _withModifiers, withCtx: _withCtx, openBlock: _openBlock, createBlock: _createBlock } = Vue

            return function render(_ctx, _cache) {
              const _component_q_form = _resolveComponent("q-form")

              return (_openBlock(), _createBlock(_component_q_form, {
                ref: "qForm",
                onSubmit: _withModifiers(_ctx.submitForm, ["prevent"]),
                onReset: _withModifiers(_ctx.resetForm, ["prevent"]),
                autocapitalize: "off",
                autocomplete: "off"
              }, {
                default: _withCtx(() => [
                  _createElementVNode("fieldset", {
                    disabled: _ctx.disable,
                    style: {"border":"0","padding":"0","margin":"0","min-width":"0"}
                  }, [
                    _renderSlot(_ctx.$slots, "default", {
                      fields: _ctx.fields,
                      checkboxAllState: _ctx.checkboxAllState,
                      setCheckboxAllState: _ctx.setCheckboxAllState,
                      checkboxStates: _ctx.checkboxStates,
                      clickCheckbox: _ctx.clickCheckbox,
                      addCheckboxParameters: _ctx.addCheckboxParameters,
                      blurSubmitForm: _ctx.blurSubmitForm,
                      hasFieldsChanged: _ctx.hasFieldsChanged,
                      fieldChanged: _ctx.fieldChanged
                    })
                  ], 8, ["disabled"])
                ]),
                _: 3
              }, 8, ["onSubmit", "onReset"]))
            }
        } },
        "m-form-column-config": { hash: "c685e8cd", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, createVNode: _createVNode, createBlock: _createBlock, createCommentVNode: _createCommentVNode, resolveDirective: _resolveDirective, withDirectives: _withDirectives, withModifiers: _withModifiers } = Vue

            return function render(_ctx, _cache) {
              const _component_q_item_label = _resolveComponent("q-item-label")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_btn_dropdown = _resolveComponent("q-btn-dropdown")
              const _component_q_btn_group = _resolveComponent("q-btn-group")
              const _component_m_form = _resolveComponent("m-form")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_openBlock(), _createBlock(_component_m_form, {
                ref: "mForm",
                id: _ctx.id,
                action: _ctx.action
              }, {
                default: _withCtx(() => [
                  _createElementVNode("p", { class: "m-muted" }, _toDisplayString(_ctx.t('Choose which fields appear and arrange them within each column.')), 1),
                  _createElementVNode("div", { class: "m-column-config-fields" }, [
                    (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.columns, (column, columnIdx) => {
                      return (_openBlock(), _createBlock(_component_q_list, {
                        key: column.id,
                        bordered: "",
                        dense: "",
                        class: "q-mb-sm rounded-borders"
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_item_label, { header: "" }, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(column.label), 1)
                            ]),
                            _: 2
                          }, 1024),
                          (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(column.children, (field, fieldIdx) => {
                            return (_openBlock(), _createBlock(_component_q_item, {
                              key: field.id,
                              "data-column-field": field.id
                            }, {
                              default: _withCtx(() => [
                                (columnIdx !== 0)
                                  ? (_openBlock(), _createBlock(_component_q_item_section, {
                                      key: 0,
                                      side: ""
                                    }, {
                                      default: _withCtx(() => [
                                        _createVNode(_component_q_btn, {
                                          flat: "",
                                          round: "",
                                          dense: "",
                                          size: "sm",
                                          icon: "close",
                                          "data-action": "hide",
                                          "aria-label": _ctx.t('Hide field'),
                                          onClick: $event => (_ctx.hideField(columnIdx, fieldIdx))
                                        }, {
                                          default: _withCtx(() => [
                                            _createVNode(_component_q_tooltip, null, {
                                              default: _withCtx(() => [
                                                _createTextVNode(_toDisplayString(_ctx.t('Hide')), 1)
                                              ]),
                                              _: 1
                                            })
                                          ]),
                                          _: 1
                                        }, 8, ["aria-label", "onClick"])
                                      ]),
                                      _: 2
                                    }, 1024))
                                  : _createCommentVNode("", true),
                                _createVNode(_component_q_item_section, null, {
                                  default: _withCtx(() => [
                                    _createVNode(_component_q_item_label, null, {
                                      default: _withCtx(() => [
                                        _createTextVNode(_toDisplayString(field.label), 1)
                                      ]),
                                      _: 2
                                    }, 1024)
                                  ]),
                                  _: 2
                                }, 1024),
                                (columnIdx === 0)
                                  ? (_openBlock(), _createBlock(_component_q_item_section, {
                                      key: 1,
                                      side: ""
                                    }, {
                                      default: _withCtx(() => [
                                        _createVNode(_component_q_btn_dropdown, {
                                          dense: "",
                                          flat: "",
                                          "no-caps": "",
                                          label: _ctx.t('Display'),
                                          "data-action": "display",
                                          "aria-label": _ctx.t('Display field'),
                                          class: "m-btn-tonal"
                                        }, {
                                          default: _withCtx(() => [
                                            _createVNode(_component_q_list, { dense: "" }, {
                                              default: _withCtx(() => [
                                                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.columns.slice(1), (toColumn, toColumnIdx) => {
                                                  return _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                                    key: toColumn.id,
                                                    clickable: "",
                                                    onClick: $event => (_ctx.moveToCol(columnIdx, fieldIdx, toColumnIdx+1))
                                                  }, {
                                                    default: _withCtx(() => [
                                                      _createVNode(_component_q_item_section, null, {
                                                        default: _withCtx(() => [
                                                          _createTextVNode(_toDisplayString(toColumn.label), 1)
                                                        ]),
                                                        _: 2
                                                      }, 1024)
                                                    ]),
                                                    _: 2
                                                  }, 1032, ["onClick"])), [
                                                    [_directive_close_popup]
                                                  ])
                                                }), 128)),
                                                _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                                  clickable: "",
                                                  onClick: $event => (_ctx.moveToCol(columnIdx, fieldIdx, _ctx.columns.length+1))
                                                }, {
                                                  default: _withCtx(() => [
                                                    _createVNode(_component_q_item_section, null, {
                                                      default: _withCtx(() => [
                                                        _createTextVNode(_toDisplayString(_ctx.t('New Column')), 1)
                                                      ]),
                                                      _: 1
                                                    })
                                                  ]),
                                                  _: 1
                                                }, 8, ["onClick"])), [
                                                  [_directive_close_popup]
                                                ])
                                              ]),
                                              _: 2
                                            }, 1024)
                                          ]),
                                          _: 2
                                        }, 1032, ["label", "aria-label"])
                                      ]),
                                      _: 2
                                    }, 1024))
                                  : (_openBlock(), _createBlock(_component_q_item_section, {
                                      key: 2,
                                      side: ""
                                    }, {
                                      default: _withCtx(() => [
                                        _createVNode(_component_q_btn_group, { flat: "" }, {
                                          default: _withCtx(() => [
                                            _createVNode(_component_q_btn, {
                                              disabled: columnIdx <= 1,
                                              dense: "",
                                              flat: "",
                                              size: "sm",
                                              icon: "west",
                                              "data-action": "previous-column",
                                              "aria-label": _ctx.t('Move to previous column'),
                                              onClick: $event => (_ctx.moveToCol(columnIdx, fieldIdx, columnIdx-1))
                                            }, {
                                              default: _withCtx(() => [
                                                _createVNode(_component_q_tooltip, null, {
                                                  default: _withCtx(() => [
                                                    _createTextVNode(_toDisplayString(_ctx.t('Move to previous column')), 1)
                                                  ]),
                                                  _: 1
                                                })
                                              ]),
                                              _: 1
                                            }, 8, ["disabled", "aria-label", "onClick"]),
                                            _createVNode(_component_q_btn, {
                                              disabled: fieldIdx === 0,
                                              dense: "",
                                              flat: "",
                                              size: "sm",
                                              icon: "expand_less",
                                              "data-action": "up",
                                              "aria-label": _ctx.t('Move up within column'),
                                              onClick: $event => (_ctx.moveInCol(columnIdx, fieldIdx, fieldIdx-1))
                                            }, {
                                              default: _withCtx(() => [
                                                _createVNode(_component_q_tooltip, null, {
                                                  default: _withCtx(() => [
                                                    _createTextVNode(_toDisplayString(_ctx.t('Move up within column')), 1)
                                                  ]),
                                                  _: 1
                                                })
                                              ]),
                                              _: 1
                                            }, 8, ["disabled", "aria-label", "onClick"]),
                                            _createVNode(_component_q_btn, {
                                              disabled: (fieldIdx + 1) === column.children.length,
                                              dense: "",
                                              flat: "",
                                              size: "sm",
                                              icon: "expand_more",
                                              "data-action": "down",
                                              "aria-label": _ctx.t('Move down within column'),
                                              onClick: $event => (_ctx.moveInCol(columnIdx, fieldIdx, fieldIdx+1))
                                            }, {
                                              default: _withCtx(() => [
                                                _createVNode(_component_q_tooltip, null, {
                                                  default: _withCtx(() => [
                                                    _createTextVNode(_toDisplayString(_ctx.t('Move down within column')), 1)
                                                  ]),
                                                  _: 1
                                                })
                                              ]),
                                              _: 1
                                            }, 8, ["disabled", "aria-label", "onClick"]),
                                            _createVNode(_component_q_btn, {
                                              dense: "",
                                              flat: "",
                                              size: "sm",
                                              icon: "east",
                                              "data-action": "next-column",
                                              "aria-label": _ctx.t('Move to next column'),
                                              onClick: $event => (_ctx.moveToCol(columnIdx, fieldIdx, columnIdx+1))
                                            }, {
                                              default: _withCtx(() => [
                                                _createVNode(_component_q_tooltip, null, {
                                                  default: _withCtx(() => [
                                                    _createTextVNode(_toDisplayString(_ctx.t('Move to next column')), 1)
                                                  ]),
                                                  _: 1
                                                })
                                              ]),
                                              _: 1
                                            }, 8, ["aria-label", "onClick"])
                                          ]),
                                          _: 2
                                        }, 1024)
                                      ]),
                                      _: 2
                                    }, 1024))
                              ]),
                              _: 2
                            }, 1032, ["data-column-field"]))
                          }), 128))
                        ]),
                        _: 2
                      }, 1024))
                    }), 128))
                  ]),
                  _createElementVNode("div", { class: "m-dialog-actions q-mt-md" }, [
                    _createVNode(_component_q_btn, {
                      dense: "",
                      unelevated: "",
                      "no-caps": "",
                      color: "primary",
                      onClick: _withModifiers($event => (_ctx.saveColumns()), ["prevent"]),
                      label: _ctx.t('Save Changes')
                    }, null, 8, ["onClick", "label"]),
                    _createVNode(_component_q_btn, {
                      dense: "",
                      flat: "",
                      "no-caps": "",
                      onClick: _withModifiers($event => (_ctx.resetColumns()), ["prevent"]),
                      label: _ctx.t('Undo Changes')
                    }, null, 8, ["onClick", "label"]),
                    _createVNode(_component_q_btn, {
                      dense: "",
                      flat: "",
                      "no-caps": "",
                      onClick: _withModifiers($event => (_ctx.resetToDefault()), ["prevent"]),
                      label: _ctx.t('Reset to Default')
                    }, null, 8, ["onClick", "label"])
                  ])
                ]),
                _: 1
              }, 8, ["id", "action"]))
            }
        } },
        "m-form-go-page": { hash: "611ad806", make: function (Vue) {
            const { resolveComponent: _resolveComponent, createVNode: _createVNode, withCtx: _withCtx, withModifiers: _withModifiers, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode } = Vue

            return function render(_ctx, _cache) {
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_input = _resolveComponent("q-input")
              const _component_q_form = _resolveComponent("q-form")

              return (!_ctx.formList || (_ctx.formList.paginate && _ctx.formList.paginate.pageMaxIndex > 4))
                ? (_openBlock(), _createBlock(_component_q_form, {
                    key: 0,
                    onSubmit: _withModifiers(_ctx.goPage, ["prevent"]),
                    class: "q-mx-xs"
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_input, {
                        dense: "",
                        outlined: "",
                        "hide-bottom-space": "",
                        modelValue: _ctx.pageIndex,
                        "onUpdate:modelValue": $event => ((_ctx.pageIndex) = $event),
                        type: "text",
                        name: "pageIndex",
                        placeholder: "Page #",
                        style: {"width":"96px"},
                        "input-class": "text-center",
                        rules: [val => /^\d*$/.test(val) || 'digits only', val => !val || ((_ctx.formList && +val <= _ctx.formList.paginate.pageMaxIndex + 1) || (_ctx.maxIndex && +val <= _ctx.maxIndex + 1)) || 'higher than max']
                      }, {
                        append: _withCtx(() => [
                          _createVNode(_component_q_btn, {
                            flat: "",
                            round: "",
                            dense: "",
                            size: "sm",
                            type: "submit",
                            icon: "arrow_forward",
                            "aria-label": "Go to page"
                          })
                        ]),
                        _: 1
                      }, 8, ["modelValue", "onUpdate:modelValue", "rules"])
                    ]),
                    _: 1
                  }, 8, ["onSubmit"]))
                : _createCommentVNode("", true)
            }
        } },
        "m-form-link": { hash: "a0151030", make: function (Vue) {
            const { renderSlot: _renderSlot, createElementVNode: _createElementVNode, resolveComponent: _resolveComponent, withModifiers: _withModifiers, withCtx: _withCtx, openBlock: _openBlock, createBlock: _createBlock } = Vue

            return function render(_ctx, _cache) {
              const _component_q_form = _resolveComponent("q-form")

              return (_openBlock(), _createBlock(_component_q_form, {
                ref: "qForm",
                onSubmit: _withModifiers(_ctx.submitForm, ["prevent"]),
                onReset: _withModifiers(_ctx.resetForm, ["prevent"]),
                autocapitalize: "off",
                autocomplete: "off"
              }, {
                default: _withCtx(() => [
                  _createElementVNode("fieldset", {
                    disabled: _ctx.disable,
                    style: {"border":"0","padding":"0","margin":"0","min-width":"0"}
                  }, [
                    _renderSlot(_ctx.$slots, "default", {
                      clearForm: _ctx.clearForm,
                      fields: _ctx.fields,
                      hasFieldsChanged: _ctx.hasFieldsChanged,
                      fieldChanged: _ctx.fieldChanged
                    })
                  ], 8, ["disabled"])
                ]),
                _: 3
              }, 8, ["onSubmit", "onReset"]))
            }
        } },
        "m-form-list": { hash: "3cd3f5c9", make: function (Vue) {
            const { renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, renderSlot: _renderSlot, resolveComponent: _resolveComponent, withCtx: _withCtx, createBlock: _createBlock, createCommentVNode: _createCommentVNode, createElementVNode: _createElementVNode, createVNode: _createVNode, normalizeClass: _normalizeClass, resolveDirective: _resolveDirective, withDirectives: _withDirectives } = Vue

            return function render(_ctx, _cache) {
              const _component_m_form = _resolveComponent("m-form")
              const _component_q_space = _resolveComponent("q-space")
              const _component_m_form_paginate = _resolveComponent("m-form-paginate")
              const _component_m_form_go_page = _resolveComponent("m-form-go-page")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_m_form_link = _resolveComponent("m-form-link")
              const _component_q_checkbox = _resolveComponent("q-checkbox")
              const _directive_m_columns = _resolveDirective("m-columns")

              return (_openBlock(), _createElementBlock("div", null, [
                (!_ctx.multi && !_ctx.skipForm)
                  ? (_openBlock(true), _createElementBlock(_Fragment, { key: 0 }, _renderList(_ctx.rowList, (fields, rowIndex) => {
                      return (_openBlock(), _createBlock(_component_m_form, {
                        key: rowIndex,
                        name: _ctx.idVal+'_'+rowIndex,
                        id: _ctx.idVal+'_'+rowIndex,
                        action: _ctx.action,
                        "fields-initial": fields
                      }, {
                        default: _withCtx(() => [
                          _renderSlot(_ctx.$slots, "rowForm", {
                            fields: fields,
                            rowIndex: rowIndex
                          })
                        ]),
                        _: 2
                      }, 1032, ["name", "id", "action", "fields-initial"]))
                    }), 128))
                  : _createCommentVNode("", true),
                (_ctx.multi && !_ctx.skipForm)
                  ? (_openBlock(), _createBlock(_component_m_form, {
                      key: 1,
                      name: _ctx.idVal,
                      id: _ctx.idVal,
                      action: _ctx.action,
                      "fields-initial": _ctx.multiFields
                    }, {
                      default: _withCtx(() => [
                        _createElementVNode("input", {
                          type: "hidden",
                          name: "moquiFormName",
                          value: _ctx.name
                        }, null, 8, ["value"]),
                        _createElementVNode("input", {
                          type: "hidden",
                          name: "_isMulti",
                          value: "true"
                        }),
                        (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.rowList, (fields, rowIndex) => {
                          return _renderSlot(_ctx.$slots, "rowForm", {
                            fields: fields,
                            rowIndex: rowIndex
                          }, undefined, undefined, rowIndex)
                        }), 128))
                      ]),
                      _: 3
                    }, 8, ["name", "id", "action", "fields-initial"]))
                  : _createCommentVNode("", true),
                _createElementVNode("div", {
                  class: _normalizeClass(["q-my-sm q-table__container q-table__card q-table--horizontal-separator q-table--dense q-table--flat", {'q-table--dark':_ctx.$q.dark.isActive}])
                }, [
                  _createElementVNode("div", { class: "form-list-nav-row row items-center" }, [
                    _renderSlot(_ctx.$slots, "navStart"),
                    _createVNode(_component_q_space),
                    _createVNode(_component_m_form_paginate, {
                      paginate: _ctx.paginate,
                      "form-list": this
                    }, null, 8, ["paginate"]),
                    _createVNode(_component_m_form_go_page, {
                      "id-val": _ctx.idVal,
                      "form-list": this
                    }, null, 8, ["id-val"]),
                    (_ctx.csvButton)
                      ? (_openBlock(), _createBlock(_component_q_btn, {
                          key: 0,
                          dense: "",
                          flat: "",
                          "no-caps": "",
                          icon: "download",
                          type: "a",
                          download: "",
                          href: _ctx.csvUrl,
                          label: "CSV"
                        }, null, 8, ["href"]))
                      : _createCommentVNode("", true),
                    _renderSlot(_ctx.$slots, "nav")
                  ]),
                  (!_ctx.skipHeader && _ctx.headerForm && !_ctx.headerDialog)
                    ? (_openBlock(), _createBlock(_component_m_form_link, {
                        key: 0,
                        name: _ctx.idVal+'_header',
                        id: _ctx.idVal+'_header',
                        action: _ctx.$root.currentLinkPath,
                        "fields-initial": _ctx.searchObj
                      }, {
                        default: _withCtx((formProps) => [
                          _renderSlot(_ctx.$slots, "headerForm", {
                            search: formProps.fields
                          })
                        ]),
                        _: 3
                      }, 8, ["name", "id", "action", "fields-initial"]))
                    : _createCommentVNode("", true),
                  _withDirectives((_openBlock(), _createElementBlock("div", {
                    role: "grid",
                    class: "table q-table",
                    "aria-multiselectable": _ctx.selection ? 'true' : null,
                    id: _ctx.idVal+'_table',
                    "data-count": _ctx.paginate && _ctx.paginate.count,
                    "data-page-index": _ctx.paginate && _ctx.paginate.pageIndex,
                    "data-page-size": _ctx.paginate && _ctx.paginate.pageSize
                  }, [
                    (!_ctx.skipHeader)
                      ? (_openBlock(), _createElementBlock("div", {
                          key: 0,
                          role: "rowgroup",
                          class: "thead"
                        }, [
                          _createElementVNode("div", {
                            role: "row",
                            class: "tr"
                          }, [
                            (_ctx.selection)
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 0,
                                  role: "columnheader",
                                  class: "th m-sel"
                                }, [
                                  _createVNode(_component_q_checkbox, {
                                    dense: "",
                                    size: "sm",
                                    "model-value": _ctx.allSelected,
                                    "onUpdate:modelValue": _ctx.selectAll
                                  }, null, 8, ["model-value", "onUpdate:modelValue"])
                                ]))
                              : _createCommentVNode("", true),
                            _renderSlot(_ctx.$slots, "header", {
                              search: _ctx.searchObj,
                              sortBy: _ctx.sortBy,
                              orderBy: _ctx.orderBy
                            })
                          ])
                        ]))
                      : _createCommentVNode("", true),
                    _createElementVNode("div", {
                      role: "rowgroup",
                      class: "tbody"
                    }, [
                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.rowList, (fields, rowIndex) => {
                        return (_openBlock(), _createElementBlock(_Fragment, { key: rowIndex }, [
                          _createElementVNode("div", {
                            role: "row",
                            class: _normalizeClass(["tr", {selected:_ctx.selected[rowIndex]}]),
                            tabindex: rowIndex === 0 ? 0 : -1,
                            "aria-selected": (_ctx.selection ? !!_ctx.selected[rowIndex] : rowIndex === 0) ? 'true' : 'false',
                            "aria-current": _ctx.selection && rowIndex === 0 ? 'true' : null
                          }, [
                            (_ctx.selection)
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 0,
                                  role: "gridcell",
                                  class: "td m-sel"
                                }, [
                                  _createVNode(_component_q_checkbox, {
                                    dense: "",
                                    size: "sm",
                                    "model-value": !!_ctx.selected[rowIndex],
                                    "onUpdate:modelValue": $event => (_ctx.selected[rowIndex] = $event)
                                  }, null, 8, ["model-value", "onUpdate:modelValue"])
                                ]))
                              : _createCommentVNode("", true),
                            _renderSlot(_ctx.$slots, "row", {
                              fields: fields,
                              rowIndex: rowIndex,
                              selected: !!_ctx.selected[rowIndex]
                            })
                          ], 10, ["tabindex", "aria-selected", "aria-current"]),
                          (fields.aggregateSubList && fields.aggregateSubList.length)
                            ? (_openBlock(true), _createElementBlock(_Fragment, { key: 0 }, _renderList(fields.aggregateSubList, (subRow, subIndex) => {
                                return (_openBlock(), _createElementBlock("div", {
                                  key: rowIndex+'_'+subIndex,
                                  role: "row",
                                  class: "tr form-list-sub-row"
                                }, [
                                  _renderSlot(_ctx.$slots, "subRow", {
                                    row: fields,
                                    subRow: subRow,
                                    subIndex: subIndex
                                  })
                                ]))
                              }), 128))
                            : _createCommentVNode("", true)
                        ], 64))
                      }), 128)),
                      (!_ctx.rowList.length && !_ctx.loading)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 0,
                            role: "row",
                            class: "tr"
                          }, [
                            _createElementVNode("div", {
                              role: "gridcell",
                              class: "td"
                            }, "No results found")
                          ]))
                        : _createCommentVNode("", true)
                    ])
                  ], 8, ["aria-multiselectable", "id", "data-count", "data-page-index", "data-page-size"])), [
                    [_directive_m_columns]
                  ]),
                  (_ctx.paginate && _ctx.paginate.pageMaxIndex > 0)
                    ? (_openBlock(), _createElementBlock("div", {
                        key: 1,
                        class: "form-list-nav-row row items-center"
                      }, [
                        _createVNode(_component_q_space),
                        _createVNode(_component_m_form_go_page, {
                          "id-val": _ctx.idVal,
                          "form-list": this
                        }, null, 8, ["id-val"]),
                        _createVNode(_component_m_form_paginate, {
                          paginate: _ctx.paginate,
                          "form-list": this
                        }, null, 8, ["paginate"])
                      ]))
                    : _createCommentVNode("", true)
                ], 2)
              ]))
            }
        } },
        "m-form-paginate": { hash: "9359f107", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, resolveComponent: _resolveComponent, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, createElementBlock: _createElementBlock } = Vue

            return function render(_ctx, _cache) {
              const _component_q_pagination = _resolveComponent("q-pagination")

              return (_ctx.paginate && _ctx.paginate.count > 1)
                ? (_openBlock(), _createElementBlock("div", {
                    key: 0,
                    class: "row no-wrap items-center"
                  }, [
                    _createElementVNode("span", { class: "text-caption text-grey-7 q-mx-sm" }, _toDisplayString(_ctx.paginate.pageRangeLow) + "-" + _toDisplayString(_ctx.paginate.pageRangeHigh) + " / " + _toDisplayString(_ctx.paginate.count), 1),
                    (_ctx.paginate.pageMaxIndex > 0)
                      ? (_openBlock(), _createBlock(_component_q_pagination, {
                          key: 0,
                          "model-value": _ctx.paginate.pageIndex + 1,
                          "onUpdate:modelValue": $event => (_ctx.setIndex($event - 1)),
                          max: _ctx.paginate.pageMaxIndex + 1,
                          "max-pages": 7,
                          "direction-links": "",
                          "boundary-links": "",
                          size: "sm",
                          flat: "",
                          "active-design": "unelevated",
                          color: _ctx.$q.dark.isActive ? 'grey-4' : 'grey-8',
                          "active-color": "primary"
                        }, null, 8, ["model-value", "onUpdate:modelValue", "max", "color"]))
                      : _createCommentVNode("", true)
                  ]))
                : _createCommentVNode("", true)
            }
        } },
        "m-html-view": { hash: "b2da5b44", make: function (Vue) {
            const { resolveComponent: _resolveComponent, createVNode: _createVNode, toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, normalizeClass: _normalizeClass, normalizeStyle: _normalizeStyle } = Vue

            return function render(_ctx, _cache) {
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_btn = _resolveComponent("q-btn")

              return (_openBlock(), _createElementBlock("div", {
                class: "m-html-view",
                "data-state": _ctx.state,
                "data-blocked": _ctx.blocked
              }, [
                (_ctx.blocked && !_ctx.remoteAllowed && _ctx.imagesBar)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 0,
                      class: "m-html-view-images row items-center no-wrap"
                    }, [
                      _createVNode(_component_q_icon, {
                        name: "sym_o_hide_image",
                        size: "xs",
                        class: "q-mr-sm"
                      }),
                      _createElementVNode("span", { class: "col m-muted" }, _toDisplayString(_ctx.t("Images from this sender are hidden")), 1),
                      _createVNode(_component_q_btn, {
                        flat: "",
                        dense: "",
                        "no-caps": "",
                        color: "primary",
                        class: "m-html-view-show",
                        label: _ctx.t('Show images'),
                        onClick: _ctx.showImages
                      }, null, 8, ["label", "onClick"])
                    ]))
                  : _createCommentVNode("", true),
                _createElementVNode("iframe", {
                  ref: "frame",
                  class: _normalizeClass(["m-html-view-frame", {'m-html-view-card': _ctx.designed && _ctx.isDark}]),
                  title: _ctx.title,
                  sandbox: "allow-same-origin allow-popups allow-popups-to-escape-sandbox",
                  referrerpolicy: "no-referrer",
                  srcdoc: _ctx.srcdoc,
                  style: _normalizeStyle(_ctx.frameStyle),
                  onLoad: _ctx.onLoad
                }, null, 46, ["title", "srcdoc", "onLoad"])
              ], 8, ["data-state", "data-blocked"]))
            }
        } },
        "m-link": { hash: "b796de11", make: function (Vue) {
            const { renderSlot: _renderSlot, openBlock: _openBlock, createElementBlock: _createElementBlock } = Vue

            return function render(_ctx, _cache) {
              return (_openBlock(), _createElementBlock("a", {
                href: _ctx.disable ? undefined : _ctx.anchorHref,
                target: _ctx.target || undefined,
                "aria-disabled": _ctx.disable || undefined,
                tabindex: _ctx.disable ? -1 : undefined,
                onClick: _ctx.go,
                class: "q-link"
              }, [
                _renderSlot(_ctx.$slots, "default")
              ], 8, ["href", "target", "aria-disabled", "tabindex", "onClick"]))
            }
        } },
        "m-list-tree": { hash: "f5d4492", make: function (Vue) {
            const { renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, createVNode: _createVNode, resolveDirective: _resolveDirective, createBlock: _createBlock, withDirectives: _withDirectives, createElementVNode: _createElementVNode, normalizeClass: _normalizeClass, renderSlot: _renderSlot, createCommentVNode: _createCommentVNode, normalizeStyle: _normalizeStyle } = Vue

            return function render(_ctx, _cache) {
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_btn_dropdown = _resolveComponent("q-btn-dropdown")
              const _component_m_tree_lead = _resolveComponent("m-tree-lead")
              const _component_q_skeleton = _resolveComponent("q-skeleton")
              const _component_q_btn = _resolveComponent("q-btn")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_openBlock(), _createElementBlock("div", {
                class: _normalizeClass(["m-list-tree", {'m-list-tree--dragging': !!_ctx.dragKey}])
              }, [
                _createElementVNode("div", { class: "m-tree-bar row items-center no-wrap" }, [
                  _createVNode(_component_q_btn_dropdown, {
                    flat: "",
                    dense: "",
                    "no-caps": "",
                    icon: "sym_o_unfold_more",
                    class: "m-tree-expand",
                    label: _ctx.labels.expand
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_list, { dense: "" }, {
                        default: _withCtx(() => [
                          (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.levelOptions, (option) => {
                            return _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                              key: option.value,
                              clickable: "",
                              active: _ctx.level === option.value,
                              "data-level": option.value,
                              onClick: $event => (_ctx.expandTo(option.value))
                            }, {
                              default: _withCtx(() => [
                                _createVNode(_component_q_item_section, null, {
                                  default: _withCtx(() => [
                                    _createTextVNode(_toDisplayString(option.label), 1)
                                  ]),
                                  _: 2
                                }, 1024)
                              ]),
                              _: 2
                            }, 1032, ["active", "data-level", "onClick"])), [
                              [_directive_close_popup]
                            ])
                          }), 128))
                        ]),
                        _: 1
                      })
                    ]),
                    _: 1
                  }, 8, ["label"])
                ]),
                _createElementVNode("div", {
                  class: _normalizeClass(["q-my-sm q-table__container q-table__card q-table--horizontal-separator q-table--dense q-table--flat", {'q-table--dark': _ctx.$q.dark.isActive, 'q-table__card--dark': _ctx.$q.dark.isActive, 'q-dark': _ctx.$q.dark.isActive}])
                }, [
                  _createElementVNode("div", {
                    class: "table q-table m-tree-table",
                    role: "treegrid",
                    "aria-label": _ctx.labels.tree
                  }, [
                    _createElementVNode("div", { class: "thead" }, [
                      _createElementVNode("div", {
                        class: "tr",
                        role: "row"
                      }, [
                        (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.tree.columns, (column, c) => {
                          return (_openBlock(), _createElementBlock("div", {
                            key: 'h' + c,
                            class: _normalizeClass(["th", column.align === 'right' ? 'text-right' : 'text-left']),
                            role: "columnheader"
                          }, _toDisplayString(column.label), 3))
                        }), 128)),
                        (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.rollups, (rollup) => {
                          return (_openBlock(), _createElementBlock("div", {
                            key: 'r' + rollup.name,
                            class: "th text-right m-tree-rollup",
                            role: "columnheader"
                          }, _toDisplayString(rollup.label), 1))
                        }), 128))
                      ])
                    ]),
                    _createElementVNode("div", {
                      ref: "body",
                      class: "tbody",
                      onKeydown: _ctx.onKey
                    }, [
                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.rows, (entry) => {
                        return (_openBlock(), _createElementBlock(_Fragment, {
                          key: entry.id
                        }, [
                          (entry.kind === 'row')
                            ? (_openBlock(), _createElementBlock("div", {
                                key: 0,
                                class: _normalizeClass(["tr m-tree-row", entry.classes]),
                                role: "row",
                                "data-tree-key": entry.key,
                                tabindex: entry.key === _ctx.focusShown ? 0 : -1,
                                "aria-level": entry.level,
                                "aria-setsize": entry.setsize,
                                "aria-posinset": entry.posinset,
                                "aria-expanded": entry.parent ? String(entry.open) : null,
                                "aria-selected": entry.selected ? 'true' : null,
                                draggable: _ctx.canMove && !entry.muted && _ctx.armed === entry.key ? 'true' : null,
                                onClick: $event => (_ctx.onRowClick($event, entry)),
                                onFocus: $event => (_ctx.focusKey = entry.key),
                                onPointerdown: $event => (_ctx.arm($event, entry)),
                                onDragstart: $event => (_ctx.onDragStart($event, entry)),
                                onDragover: $event => (_ctx.onDragOver($event, entry)),
                                onDrop: $event => (_ctx.onDrop($event, entry)),
                                onDragend: _ctx.onDragEnd
                              }, [
                                _renderSlot(_ctx.$slots, 'tree_' + entry.index, {
                                  t: entry.t,
                                  row: entry.row
                                }, () => [
                                  _renderSlot(_ctx.$slots, "tree", {
                                    t: entry.t,
                                    row: entry.row
                                  }, () => [
                                    (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.tree.columns, (column, c) => {
                                      return (_openBlock(), _createElementBlock("div", {
                                        key: c,
                                        class: _normalizeClass(["td", column.align === 'right' ? 'text-right' : null])
                                      }, [
                                        (c === 0)
                                          ? (_openBlock(), _createElementBlock("div", {
                                              key: 0,
                                              class: "m-tree-cell row no-wrap items-center"
                                            }, [
                                              _createVNode(_component_m_tree_lead, {
                                                t: entry.t
                                              }, null, 8, ["t"]),
                                              _createElementVNode("div", { class: "m-tree-label" }, _toDisplayString(_ctx.cellText(entry.row, column)), 1)
                                            ]))
                                          : (_openBlock(), _createElementBlock(_Fragment, { key: 1 }, [
                                              _createTextVNode(_toDisplayString(_ctx.cellText(entry.row, column)), 1)
                                            ], 64))
                                      ], 2))
                                    }), 128))
                                  ])
                                ]),
                                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.rollups, (rollup) => {
                                  return (_openBlock(), _createElementBlock("div", {
                                    key: rollup.name,
                                    class: _normalizeClass(["td text-right m-tree-rollup", {'m-muted': !entry.parent}])
                                  }, _toDisplayString(_ctx.rollupText(entry.row, rollup.name)), 3))
                                }), 128))
                              ], 42, ["data-tree-key", "tabindex", "aria-level", "aria-setsize", "aria-posinset", "aria-expanded", "aria-selected", "draggable", "onClick", "onFocus", "onPointerdown", "onDragstart", "onDragover", "onDrop", "onDragend"]))
                            : (_openBlock(), _createElementBlock("div", {
                                key: 1,
                                class: "tr m-tree-extra",
                                "data-extra": entry.kind
                              }, [
                                _createElementVNode("div", { class: "td" }, [
                                  _createElementVNode("div", {
                                    class: "m-tree-cell row no-wrap items-center",
                                    style: _normalizeStyle({paddingLeft: (_ctx.indentOf(entry.level).px + 24) + 'px'})
                                  }, [
                                    (entry.kind === 'loading')
                                      ? (_openBlock(), _createBlock(_component_q_skeleton, {
                                          key: 0,
                                          type: "text",
                                          width: "160px",
                                          height: "20px"
                                        }))
                                      : (entry.kind === 'error')
                                        ? (_openBlock(), _createElementBlock(_Fragment, { key: 1 }, [
                                            _createElementVNode("span", { class: "text-negative" }, _toDisplayString(_ctx.labels.failed), 1),
                                            _createVNode(_component_q_btn, {
                                              flat: "",
                                              dense: "",
                                              "no-caps": "",
                                              color: "primary",
                                              class: "q-ml-sm m-tree-retry",
                                              label: _ctx.labels.retry,
                                              onClick: $event => (_ctx.fetchLevel(entry.key))
                                            }, null, 8, ["label", "onClick"])
                                          ], 64))
                                        : (_openBlock(), _createBlock(_component_q_btn, {
                                            key: 2,
                                            flat: "",
                                            dense: "",
                                            "no-caps": "",
                                            color: "primary",
                                            class: "m-tree-more",
                                            label: _ctx.labels.more,
                                            onClick: $event => (_ctx.more[entry.key] = _ctx.shownOf(entry.key) + 200)
                                          }, null, 8, ["label", "onClick"]))
                                  ], 4)
                                ]),
                                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.fillers, (n) => {
                                  return (_openBlock(), _createElementBlock("div", {
                                    key: n,
                                    class: "td"
                                  }))
                                }), 128))
                              ], 8, ["data-extra"]))
                        ], 64))
                      }), 128)),
                      (!_ctx.rows.length)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 0,
                            class: "tr"
                          }, [
                            _createElementVNode("div", { class: "td m-muted" }, _toDisplayString(_ctx.labels.empty), 1),
                            (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.fillers, (n) => {
                              return (_openBlock(), _createElementBlock("div", {
                                key: n,
                                class: "td"
                              }))
                            }), 128))
                          ]))
                        : _createCommentVNode("", true),
                      (_ctx.rollups.length && _ctx.rows.length)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 1,
                            class: "tr m-tree-total text-weight-bold"
                          }, [
                            _createElementVNode("div", { class: "td" }, _toDisplayString(_ctx.totalLabel), 1),
                            (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.tree.columns.length - 1, (n) => {
                              return (_openBlock(), _createElementBlock("div", {
                                key: 'f' + n,
                                class: "td"
                              }))
                            }), 128)),
                            (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.rollups, (rollup) => {
                              return (_openBlock(), _createElementBlock("div", {
                                key: rollup.name,
                                class: "td text-right m-tree-rollup"
                              }, _toDisplayString(_ctx.totalText(rollup.name)), 1))
                            }), 128))
                          ]))
                        : _createCommentVNode("", true)
                    ], 40, ["onKeydown"])
                  ], 8, ["aria-label"])
                ], 2)
              ], 2))
            }
        } },
        "m-list-views": { hash: "a8cd3e71", make: function (Vue) {
            const { renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, createVNode: _createVNode, resolveDirective: _resolveDirective, createBlock: _createBlock, withDirectives: _withDirectives, createCommentVNode: _createCommentVNode, normalizeClass: _normalizeClass, renderSlot: _renderSlot, createElementVNode: _createElementVNode, normalizeProps: _normalizeProps, guardReactiveProps: _guardReactiveProps, createSlots: _createSlots, withModifiers: _withModifiers, normalizeStyle: _normalizeStyle } = Vue

            return function render(_ctx, _cache) {
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_btn_dropdown = _resolveComponent("q-btn-dropdown")
              const _component_q_space = _resolveComponent("q-space")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_btn_toggle = _resolveComponent("q-btn-toggle")
              const _component_m_list_tree = _resolveComponent("m-list-tree")
              const _component_q_badge = _resolveComponent("q-badge")
              const _component_q_card = _resolveComponent("q-card")
              const _component_q_separator = _resolveComponent("q-separator")
              const _component_q_item_label = _resolveComponent("q-item-label")
              const _component_q_menu = _resolveComponent("q-menu")
              const _component_m_dynamic_container = _resolveComponent("m-dynamic-container")
              const _component_m_text_line = _resolveComponent("m-text-line")
              const _component_m_date_time = _resolveComponent("m-date-time")
              const _component_m_form = _resolveComponent("m-form")
              const _component_m_dialog = _resolveComponent("m-dialog")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_openBlock(), _createElementBlock("div", {
                class: _normalizeClass(["m-list-views", ['m-list-views--' + _ctx.current, {'m-list-views--peek': _ctx.peekShown}]]),
                id: _ctx.id,
                "data-view": _ctx.current
              }, [
                (_ctx.viewOptions.length > 1 || _ctx.peekAvailable)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 0,
                      class: "m-list-views-bar row items-center no-wrap"
                    }, [
                      (_ctx.current === 'board' && _ctx.groupOptions.length > 1)
                        ? (_openBlock(), _createBlock(_component_q_btn_dropdown, {
                            key: 0,
                            flat: "",
                            dense: "",
                            "no-caps": "",
                            class: "m-board-group",
                            label: _ctx.labels.groupBy + ': ' + _ctx.groupLabel
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_list, { dense: "" }, {
                                default: _withCtx(() => [
                                  (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.groupOptions, (option) => {
                                    return _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                      key: option.field,
                                      clickable: "",
                                      active: option.field === _ctx.boardView.groupField,
                                      "data-group": option.field,
                                      onClick: $event => (_ctx.setGroup(option.field))
                                    }, {
                                      default: _withCtx(() => [
                                        _createVNode(_component_q_item_section, null, {
                                          default: _withCtx(() => [
                                            _createTextVNode(_toDisplayString(option.label), 1)
                                          ]),
                                          _: 2
                                        }, 1024)
                                      ]),
                                      _: 2
                                    }, 1032, ["active", "data-group", "onClick"])), [
                                      [_directive_close_popup]
                                    ])
                                  }), 128))
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["label"]))
                        : _createCommentVNode("", true),
                      _createVNode(_component_q_space),
                      (_ctx.peekAvailable)
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 1,
                            flat: "",
                            dense: "",
                            "no-caps": "",
                            icon: "sym_o_right_panel_open",
                            class: _normalizeClass(["m-peek-toggle q-mr-sm", {'text-primary': _ctx.peekOn}]),
                            label: _ctx.labels.peek,
                            "aria-pressed": _ctx.peekOn ? 'true' : 'false',
                            onClick: $event => (_ctx.setPeek(!_ctx.peekOn))
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_tooltip, null, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.labels.peekTip), 1)
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["class", "label", "aria-pressed", "onClick"]))
                        : _createCommentVNode("", true),
                      (_ctx.viewOptions.length > 1)
                        ? (_openBlock(), _createBlock(_component_q_btn_toggle, {
                            key: 2,
                            "model-value": _ctx.current,
                            "onUpdate:modelValue": _ctx.setView,
                            dense: "",
                            unelevated: "",
                            "no-caps": "",
                            "toggle-color": "primary",
                            class: "m-list-views-toggle",
                            options: _ctx.viewOptions
                          }, {
                            list: _withCtx(() => [
                              _createVNode(_component_q_tooltip, null, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.labels.list), 1)
                                ]),
                                _: 1
                              })
                            ]),
                            board: _withCtx(() => [
                              _createVNode(_component_q_tooltip, null, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.labels.board), 1)
                                ]),
                                _: 1
                              })
                            ]),
                            calendar: _withCtx(() => [
                              _createVNode(_component_q_tooltip, null, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.labels.calendar), 1)
                                ]),
                                _: 1
                              })
                            ]),
                            tree: _withCtx(() => [
                              _createVNode(_component_q_tooltip, null, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.labels.tree), 1)
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["model-value", "onUpdate:modelValue", "options"]))
                        : _createCommentVNode("", true)
                    ]))
                  : _createCommentVNode("", true),
                _createElementVNode("div", {
                  ref: "body",
                  class: _normalizeClass(["m-list-views-body", {'row no-wrap': _ctx.peekShown}])
                }, [
                  _createElementVNode("div", {
                    class: _normalizeClass(["m-list-views-content", {'col': _ctx.peekShown}]),
                    onClick: _ctx.onPeekClick
                  }, [
                    _createElementVNode("div", { class: "m-list-views-list" }, [
                      _renderSlot(_ctx.$slots, "default")
                    ]),
                    (_ctx.current === 'tree' && _ctx.tree)
                      ? (_openBlock(), _createBlock(_component_m_list_tree, {
                          key: 0,
                          ref: "tree",
                          tree: _ctx.tree,
                          items: _ctx.items,
                          "pref-key": _ctx.prefKey,
                          find: _ctx.findOf,
                          post: _ctx.post,
                          peekable: _ctx.peekShown,
                          selected: _ctx.peekShown ? _ctx.peekKey : '',
                          "peek-field": _ctx.peek ? _ctx.peek.keyField : '',
                          onSelect: (row) => _ctx.peekSelect(_ctx.peekKeyOf(row)),
                          onMoved: _ctx.reloadRows,
                          onFocusrow: (row) => _ctx.treeFocus(_ctx.peekKeyOf(row)),
                          onKeys: (rows) => { _ctx.treeKeys = rows.map(_ctx.peekKeyOf); }
                        }, _createSlots({ _: 2 }, [
                          _renderList(_ctx.treeSlotNames(), (name) => {
                            return {
                              name: name,
                              fn: _withCtx((props) => [
                                _renderSlot(_ctx.$slots, name, _normalizeProps(_guardReactiveProps(props)))
                              ])
                            }
                          })
                        ]), 1032, ["tree", "items", "pref-key", "find", "post", "peekable", "selected", "peek-field", "onSelect", "onMoved", "onFocusrow", "onKeys"]))
                      : _createCommentVNode("", true),
                    (_ctx.current === 'board')
                      ? (_openBlock(), _createElementBlock("div", {
                          key: 1,
                          ref: "board",
                          class: _normalizeClass(["m-board row no-wrap", {'m-board--dragging': !!_ctx.dragging}])
                        }, [
                          (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.columns, (column) => {
                            return (_openBlock(), _createElementBlock("div", {
                              key: column.value,
                              class: _normalizeClass(["m-board-col column no-wrap", _ctx.dragging ? (column.value === _ctx.dragging.from ? 'm-board-col--from' : (_ctx.dragAllowed(column.value) ? 'm-board-col--target' : 'm-board-col--blocked')) : '']),
                              "data-value": column.value
                            }, [
                              _createElementVNode("div", { class: "m-board-col-head row items-center no-wrap" }, [
                                _createElementVNode("span", {
                                  class: _normalizeClass(["m-board-col-dot", 'bg-' + (column.color || 'grey-6')])
                                }, null, 2),
                                _createElementVNode("span", { class: "m-board-col-label ellipsis" }, _toDisplayString(column.label), 1),
                                _createVNode(_component_q_badge, {
                                  class: _normalizeClass(["m-board-col-count m-tonal q-ml-xs", column.color ? 'text-' + column.color : 'text-grey-8'])
                                }, {
                                  default: _withCtx(() => [
                                    _createTextVNode(_toDisplayString(column.count), 1)
                                  ]),
                                  _: 2
                                }, 1032, ["class"]),
                                _createVNode(_component_q_space),
                                (_ctx.board.sumField)
                                  ? (_openBlock(), _createElementBlock("span", {
                                      key: 0,
                                      class: "m-board-col-sum m-muted"
                                    }, _toDisplayString(_ctx.sumText(column.sum)), 1))
                                  : _createCommentVNode("", true)
                              ]),
                              _createElementVNode("div", {
                                class: "m-board-cards col",
                                "data-value": column.value
                              }, [
                                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(column.items, (item) => {
                                  return (_openBlock(), _createElementBlock("div", {
                                    key: item.index,
                                    class: _normalizeClass(["m-board-card", {'m-board-card--selected': _ctx.peekShown && !!_ctx.peekKey && _ctx.peekKey === _ctx.peekKeyOf(item.row)}]),
                                    "data-index": item.index,
                                    onClick: $event => (_ctx.openCard($event, item))
                                  }, [
                                    _renderSlot(_ctx.$slots, 'card_' + item.index, {
                                      index: item.index,
                                      row: item.row
                                    }, () => [
                                      _renderSlot(_ctx.$slots, "card", {
                                        index: item.index,
                                        row: item.row
                                      }, () => [
                                        _createElementVNode("div", { class: "m-card-title" }, _toDisplayString(_ctx.cardTitle(item.row)), 1)
                                      ])
                                    ])
                                  ], 10, ["data-index", "onClick"]))
                                }), 128))
                              ], 8, ["data-value"]),
                              (!column.count)
                                ? (_openBlock(), _createElementBlock("div", {
                                    key: 0,
                                    class: "m-board-empty m-muted"
                                  }, _toDisplayString(_ctx.labels.noCards), 1))
                                : _createCommentVNode("", true)
                            ], 10, ["data-value"]))
                          }), 128)),
                          (!_ctx.columns.length)
                            ? (_openBlock(), _createElementBlock("div", {
                                key: 0,
                                class: "m-board-empty m-muted q-pa-md"
                              }, _toDisplayString(_ctx.labels.noCards), 1))
                            : _createCommentVNode("", true)
                        ], 2))
                      : _createCommentVNode("", true),
                    (_ctx.current === 'calendar')
                      ? (_openBlock(), _createElementBlock("div", {
                          key: 2,
                          class: _normalizeClass(["m-calendar", {'m-calendar--dragging': !!_ctx.drag && _ctx.drag.moved}])
                        }, [
                          _createElementVNode("div", { class: "m-calendar-bar row items-center no-wrap" }, [
                            _createVNode(_component_q_btn, {
                              unelevated: "",
                              dense: "",
                              "no-caps": "",
                              class: "m-btn-tonal q-px-sm",
                              label: _ctx.labels.today,
                              onClick: _ctx.goToday
                            }, null, 8, ["label", "onClick"]),
                            (_ctx.calMode !== 'list')
                              ? (_openBlock(), _createElementBlock(_Fragment, { key: 0 }, [
                                  _createVNode(_component_q_btn, {
                                    flat: "",
                                    dense: "",
                                    round: "",
                                    icon: "chevron_left",
                                    class: "m-cal-prev",
                                    "aria-label": _ctx.labels.previous,
                                    onClick: $event => (_ctx.shift(-1))
                                  }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_tooltip, null, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(_ctx.labels.previous), 1)
                                        ]),
                                        _: 1
                                      })
                                    ]),
                                    _: 1
                                  }, 8, ["aria-label", "onClick"]),
                                  _createVNode(_component_q_btn, {
                                    flat: "",
                                    dense: "",
                                    round: "",
                                    icon: "chevron_right",
                                    class: "m-cal-next",
                                    "aria-label": _ctx.labels.next,
                                    onClick: $event => (_ctx.shift(1))
                                  }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_tooltip, null, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(_ctx.labels.next), 1)
                                        ]),
                                        _: 1
                                      })
                                    ]),
                                    _: 1
                                  }, 8, ["aria-label", "onClick"])
                                ], 64))
                              : _createCommentVNode("", true),
                            _createElementVNode("div", {
                              class: _normalizeClass(["m-calendar-title ellipsis q-ml-sm", _ctx.phone ? 'text-subtitle1 text-weight-medium' : 'text-h6'])
                            }, _toDisplayString(_ctx.rangeTitle), 3),
                            _createVNode(_component_q_space),
                            (_ctx.modeOptions.length > 1)
                              ? (_openBlock(), _createBlock(_component_q_btn_toggle, {
                                  key: 1,
                                  "model-value": _ctx.calMode,
                                  "onUpdate:modelValue": _ctx.setMode,
                                  dense: "",
                                  "no-caps": "",
                                  unelevated: "",
                                  "toggle-color": "primary",
                                  class: "m-cal-modes",
                                  options: _ctx.modeOptions
                                }, null, 8, ["model-value", "onUpdate:modelValue", "options"]))
                              : _createCommentVNode("", true)
                          ]),
                          (_ctx.calMode === 'month')
                            ? (_openBlock(), _createBlock(_component_q_card, {
                                key: 0,
                                flat: "",
                                bordered: "",
                                class: "m-cal-month"
                              }, {
                                default: _withCtx(() => [
                                  _createElementVNode("div", { class: "row no-wrap m-cal-dow" }, [
                                    (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.weekdayNames, (name) => {
                                      return (_openBlock(), _createElementBlock("div", {
                                        key: name,
                                        class: "col text-center text-caption m-muted"
                                      }, _toDisplayString(name), 1))
                                    }), 128))
                                  ]),
                                  (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.monthWeeks, (week) => {
                                    return (_openBlock(), _createElementBlock("div", {
                                      key: week.key,
                                      class: "row no-wrap m-cal-week"
                                    }, [
                                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(week.days, (cell) => {
                                        return (_openBlock(), _createElementBlock("div", {
                                          key: cell.day,
                                          class: _normalizeClass(["col m-cal-cell", {'m-cal-cell--out': !cell.inMonth, 'm-cal-cell--sel': _ctx.selection && _ctx.selection.day === cell.day}]),
                                          "data-day": cell.day,
                                          "data-zone": "month",
                                          onPointerdown: $event => (_ctx.onCellDown($event, cell.day, 'month', null))
                                        }, [
                                          _createElementVNode("div", { class: "m-cal-daynum" }, [
                                            _createElementVNode("span", {
                                              class: _normalizeClass({'m-cal-today': cell.isToday}),
                                              onPointerdown: _withModifiers(() => {}, ["stop"]),
                                              onClick: _withModifiers($event => (_ctx.goDay(cell.day)), ["stop"])
                                            }, _toDisplayString(cell.dayNum), 43, ["onPointerdown", "onClick"])
                                          ]),
                                          (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(cell.items.slice(0, cell.limit), (ev) => {
                                            return (_openBlock(), _createElementBlock("div", {
                                              key: ev.key,
                                              class: _normalizeClass(["m-cal-chip ellipsis", _ctx.chipClass(ev)]),
                                              "data-index": ev.index,
                                              onPointerdown: _withModifiers($event => (_ctx.onEventDown($event, ev, 'move')), ["stop"])
                                            }, [
                                              (ev.allDay)
                                                ? (_openBlock(), _createElementBlock(_Fragment, { key: 0 }, [
                                                    _createTextVNode(_toDisplayString(ev.title), 1)
                                                  ], 64))
                                                : (_openBlock(), _createElementBlock(_Fragment, { key: 1 }, [
                                                    _createElementVNode("span", {
                                                      class: _normalizeClass(["m-cal-dot", 'bg-' + ev.color])
                                                    }, null, 2),
                                                    _createElementVNode("span", { class: "m-cal-chip-time" }, _toDisplayString(ev.shortTime), 1),
                                                    _createTextVNode(" " + _toDisplayString(ev.title), 1)
                                                  ], 64))
                                            ], 42, ["data-index", "onPointerdown"]))
                                          }), 128)),
                                          (cell.items.length > cell.limit)
                                            ? (_openBlock(), _createElementBlock("div", {
                                                key: 0,
                                                class: "m-cal-more text-primary",
                                                onPointerdown: _withModifiers(() => {}, ["stop"]),
                                                onClick: _withModifiers($event => (_ctx.goDay(cell.day)), ["stop"])
                                              }, "+" + _toDisplayString(cell.items.length - cell.limit) + " " + _toDisplayString(_ctx.labels.more), 41, ["onPointerdown", "onClick"]))
                                            : _createCommentVNode("", true)
                                        ], 42, ["data-day", "onPointerdown"]))
                                      }), 128))
                                    ]))
                                  }), 128))
                                ]),
                                _: 1
                              }))
                            : (_ctx.calMode === 'week' || _ctx.calMode === 'day')
                              ? (_openBlock(), _createBlock(_component_q_card, {
                                  key: 1,
                                  flat: "",
                                  bordered: "",
                                  class: "m-cal-grid"
                                }, {
                                  default: _withCtx(() => [
                                    _createElementVNode("div", { class: "row no-wrap m-cal-head" }, [
                                      _createElementVNode("div", { class: "m-cal-gutter" }),
                                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.gridCols, (col) => {
                                        return (_openBlock(), _createElementBlock("div", {
                                          key: col.key,
                                          class: _normalizeClass(["col m-cal-head-cell text-center ellipsis", {'m-cal-head-cell--today': col.isToday}]),
                                          onClick: $event => (col.resource === null ? _ctx.goDay(col.day) : null)
                                        }, [
                                          _createElementVNode("div", {
                                            class: _normalizeClass(["text-caption", col.isToday ? 'text-primary text-weight-medium' : 'm-muted'])
                                          }, _toDisplayString(col.top), 3),
                                          _createElementVNode("div", { class: "m-cal-head-label" }, _toDisplayString(col.label), 1)
                                        ], 10, ["onClick"]))
                                      }), 128))
                                    ]),
                                    _createElementVNode("div", { class: "row no-wrap m-cal-allday" }, [
                                      _createElementVNode("div", { class: "m-cal-gutter text-caption m-muted" }, _toDisplayString(_ctx.labels.allDay), 1),
                                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.gridCols, (col) => {
                                        return (_openBlock(), _createElementBlock("div", {
                                          key: col.key,
                                          class: "col m-cal-allday-cell",
                                          "data-day": col.day,
                                          "data-res": col.resource,
                                          "data-zone": "allday",
                                          onPointerdown: $event => (_ctx.onCellDown($event, col.day, 'allday', col.resource))
                                        }, [
                                          (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(col.allDay, (ev) => {
                                            return (_openBlock(), _createElementBlock("div", {
                                              key: ev.key,
                                              class: _normalizeClass(["m-cal-chip ellipsis", _ctx.chipClass(ev)]),
                                              "data-index": ev.index,
                                              onPointerdown: _withModifiers($event => (_ctx.onEventDown($event, ev, 'move')), ["stop"])
                                            }, _toDisplayString(ev.title), 43, ["data-index", "onPointerdown"]))
                                          }), 128))
                                        ], 40, ["data-day", "data-res", "onPointerdown"]))
                                      }), 128))
                                    ]),
                                    _createElementVNode("div", {
                                      ref: "calScroll",
                                      class: "m-cal-scroll"
                                    }, [
                                      _createElementVNode("div", {
                                        class: "row no-wrap m-cal-hours",
                                        style: _normalizeStyle({height: (24 * _ctx.hourPx) + 'px'})
                                      }, [
                                        _createElementVNode("div", { class: "m-cal-gutter relative-position" }, [
                                          (_openBlock(), _createElementBlock(_Fragment, null, _renderList(23, (hour) => {
                                            return _createElementVNode("div", {
                                              key: hour,
                                              class: "m-cal-hour-label text-caption m-muted",
                                              style: _normalizeStyle({top: (hour * _ctx.hourPx - 8) + 'px'})
                                            }, _toDisplayString(_ctx.hourLabel(hour)), 5)
                                          }), 64))
                                        ]),
                                        (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.gridCols, (col) => {
                                          return (_openBlock(), _createElementBlock("div", {
                                            key: col.key,
                                            class: "col m-cal-col",
                                            style: _normalizeStyle({backgroundSize: '100% ' + _ctx.hourPx + 'px'}),
                                            "data-day": col.day,
                                            "data-res": col.resource,
                                            "data-zone": "time",
                                            onPointerdown: $event => (_ctx.onCellDown($event, col.day, 'time', col.resource))
                                          }, [
                                            (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(col.timed, (place) => {
                                              return (_openBlock(), _createElementBlock("div", {
                                                key: place.ev.key,
                                                class: _normalizeClass(["m-cal-event", _ctx.eventClass(place.ev)]),
                                                style: _normalizeStyle(_ctx.eventStyle(place)),
                                                "data-index": place.ev.index,
                                                onPointerdown: _withModifiers($event => (_ctx.onEventDown($event, place.ev, 'move')), ["stop"])
                                              }, [
                                                _createElementVNode("div", { class: "m-cal-event-title ellipsis" }, _toDisplayString(place.ev.title), 1),
                                                ((place.ev.end - place.ev.start) >= 45)
                                                  ? (_openBlock(), _createElementBlock("div", {
                                                      key: 0,
                                                      class: "m-cal-event-time ellipsis"
                                                    }, _toDisplayString(place.ev.timeText), 1))
                                                  : _createCommentVNode("", true),
                                                (_ctx.canMove && !_ctx.phone)
                                                  ? (_openBlock(), _createElementBlock("div", {
                                                      key: 1,
                                                      class: "m-cal-resize",
                                                      onPointerdown: _withModifiers($event => (_ctx.onEventDown($event, place.ev, 'resize')), ["stop"])
                                                    }, null, 40, ["onPointerdown"]))
                                                  : _createCommentVNode("", true)
                                              ], 46, ["data-index", "onPointerdown"]))
                                            }), 128)),
                                            (_ctx.selection && _ctx.selection.zone === 'time' && _ctx.selection.col === col.key)
                                              ? (_openBlock(), _createElementBlock("div", {
                                                  key: 0,
                                                  class: "m-cal-selection",
                                                  style: _normalizeStyle(_ctx.spanStyle(_ctx.selection.start, _ctx.selection.end, col.day))
                                                }, _toDisplayString(_ctx.selectionText), 5))
                                              : _createCommentVNode("", true),
                                            (col.isToday)
                                              ? (_openBlock(), _createElementBlock("div", {
                                                  key: 1,
                                                  class: "m-cal-now",
                                                  style: _normalizeStyle({top: (_ctx.nowMinutes / 60 * _ctx.hourPx) + 'px'})
                                                }, null, 4))
                                              : _createCommentVNode("", true)
                                          ], 44, ["data-day", "data-res", "onPointerdown"]))
                                        }), 128))
                                      ], 4)
                                    ], 512)
                                  ]),
                                  _: 1
                                }))
                              : (_openBlock(), _createBlock(_component_q_card, {
                                  key: 2,
                                  flat: "",
                                  bordered: "",
                                  class: "m-cal-agenda"
                                }, {
                                  default: _withCtx(() => [
                                    (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.agenda, (group, groupIndex) => {
                                      return (_openBlock(), _createElementBlock(_Fragment, {
                                        key: group.day
                                      }, [
                                        (groupIndex > 0)
                                          ? (_openBlock(), _createBlock(_component_q_separator, { key: 0 }))
                                          : _createCommentVNode("", true),
                                        _createElementVNode("div", {
                                          class: _normalizeClass(["m-cal-agenda-day text-subtitle2 q-px-md q-pt-sm", group.isToday ? 'text-primary' : ''])
                                        }, _toDisplayString(group.label), 3),
                                        _createVNode(_component_q_list, {
                                          dense: "",
                                          class: "q-pb-xs"
                                        }, {
                                          default: _withCtx(() => [
                                            (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(group.items, (ev) => {
                                              return (_openBlock(), _createBlock(_component_q_item, {
                                                key: ev.key,
                                                clickable: "",
                                                class: "m-cal-agenda-item",
                                                "data-index": ev.index,
                                                onClick: $event => (_ctx.openEvent($event, ev))
                                              }, {
                                                default: _withCtx(() => [
                                                  _createVNode(_component_q_item_section, {
                                                    side: "",
                                                    class: "m-cal-agenda-time text-caption"
                                                  }, {
                                                    default: _withCtx(() => [
                                                      _createTextVNode(_toDisplayString(ev.allDay ? _ctx.labels.allDay : (_ctx.phone ? ev.shortTime : ev.timeText)), 1)
                                                    ]),
                                                    _: 2
                                                  }, 1024),
                                                  _createVNode(_component_q_item_section, {
                                                    avatar: "",
                                                    class: "m-cal-agenda-dot"
                                                  }, {
                                                    default: _withCtx(() => [
                                                      _createElementVNode("span", {
                                                        class: _normalizeClass(["m-cal-dot", 'bg-' + ev.color])
                                                      }, null, 2)
                                                    ]),
                                                    _: 2
                                                  }, 1024),
                                                  _createVNode(_component_q_item_section, null, {
                                                    default: _withCtx(() => [
                                                      _createVNode(_component_q_item_label, null, {
                                                        default: _withCtx(() => [
                                                          _createTextVNode(_toDisplayString(ev.title), 1)
                                                        ]),
                                                        _: 2
                                                      }, 1024),
                                                      (ev.resourceLabel)
                                                        ? (_openBlock(), _createBlock(_component_q_item_label, {
                                                            key: 0,
                                                            caption: ""
                                                          }, {
                                                            default: _withCtx(() => [
                                                              _createTextVNode(_toDisplayString(ev.resourceLabel), 1)
                                                            ]),
                                                            _: 2
                                                          }, 1024))
                                                        : _createCommentVNode("", true)
                                                    ]),
                                                    _: 2
                                                  }, 1024)
                                                ]),
                                                _: 2
                                              }, 1032, ["data-index", "onClick"]))
                                            }), 128))
                                          ]),
                                          _: 2
                                        }, 1024)
                                      ], 64))
                                    }), 128)),
                                    (!_ctx.agenda.length)
                                      ? (_openBlock(), _createElementBlock("div", {
                                          key: 0,
                                          class: "q-pa-md m-muted"
                                        }, _toDisplayString(_ctx.labels.noEvents), 1))
                                      : _createCommentVNode("", true)
                                  ]),
                                  _: 1
                                })),
                          _createElementVNode("div", {
                            id: _ctx.uid + '_anchor',
                            class: "m-cal-anchor",
                            style: _normalizeStyle({left: _ctx.anchorRect.left + 'px', top: _ctx.anchorRect.top + 'px', width: _ctx.anchorRect.width + 'px', height: _ctx.anchorRect.height + 'px'})
                          }, null, 12, ["id"]),
                          _createVNode(_component_q_menu, {
                            modelValue: _ctx.pop.open,
                            "onUpdate:modelValue": $event => ((_ctx.pop.open) = $event),
                            target: '#' + _ctx.uid + '_anchor',
                            "no-parent-event": "",
                            anchor: "bottom left",
                            self: "top left",
                            class: "m-cal-pop"
                          }, {
                            default: _withCtx(() => [
                              (_ctx.pop.index !== null)
                                ? (_openBlock(), _createElementBlock("div", {
                                    key: 0,
                                    class: "m-cal-pop-body q-pa-sm"
                                  }, [
                                    _createElementVNode("div", { class: "text-caption m-muted q-mb-xs" }, _toDisplayString(_ctx.pop.when), 1),
                                    _renderSlot(_ctx.$slots, 'card_' + _ctx.pop.index, {
                                      index: _ctx.pop.index,
                                      row: _ctx.popRow
                                    }, () => [
                                      _renderSlot(_ctx.$slots, "card", {
                                        index: _ctx.pop.index,
                                        row: _ctx.popRow
                                      }, () => [
                                        _createElementVNode("div", { class: "m-card-title" }, _toDisplayString(_ctx.cardTitle(_ctx.popRow)), 1)
                                      ])
                                    ])
                                  ]))
                                : _createCommentVNode("", true)
                            ]),
                            _: 3
                          }, 8, ["modelValue", "onUpdate:modelValue", "target"]),
                          _createVNode(_component_m_dialog, {
                            modelValue: _ctx.create.open,
                            "onUpdate:modelValue": $event => ((_ctx.create.open) = $event),
                            title: _ctx.labels.newEvent,
                            width: "520"
                          }, {
                            default: _withCtx(() => [
                              (_ctx.create.open)
                                ? (_openBlock(), _createElementBlock(_Fragment, { key: 0 }, [
                                    (_ctx.create.url)
                                      ? (_openBlock(), _createBlock(_component_m_dynamic_container, {
                                          key: 0,
                                          id: _ctx.uid + '_create',
                                          url: _ctx.create.url
                                        }, null, 8, ["id", "url"]))
                                      : (_openBlock(), _createBlock(_component_m_form, {
                                          key: 1,
                                          action: _ctx.calendar.createTransition,
                                          "fields-initial": _ctx.create.initial,
                                          onSubmitted: _ctx.afterCreate
                                        }, {
                                          default: _withCtx((formProps) => [
                                            (_ctx.calendar.titleField)
                                              ? (_openBlock(), _createBlock(_component_m_text_line, {
                                                  key: 0,
                                                  modelValue: formProps.fields[_ctx.calendar.titleField],
                                                  "onUpdate:modelValue": $event => ((formProps.fields[_ctx.calendar.titleField]) = $event),
                                                  name: _ctx.calendar.titleField,
                                                  id: _ctx.uid + '_ctitle',
                                                  label: _ctx.labels.title,
                                                  required: ""
                                                }, null, 8, ["modelValue", "onUpdate:modelValue", "name", "id", "label"]))
                                              : _createCommentVNode("", true),
                                            _createElementVNode("div", { class: "row q-col-gutter-sm q-mt-xs" }, [
                                              _createElementVNode("div", { class: "col-12 col-sm-6" }, [
                                                _createVNode(_component_m_date_time, {
                                                  modelValue: formProps.fields[_ctx.startName],
                                                  "onUpdate:modelValue": $event => ((formProps.fields[_ctx.startName]) = $event),
                                                  name: _ctx.startName,
                                                  id: _ctx.uid + '_cstart',
                                                  type: _ctx.create.dateType,
                                                  label: _ctx.labels.starts
                                                }, null, 8, ["modelValue", "onUpdate:modelValue", "name", "id", "type", "label"])
                                              ]),
                                              (_ctx.calendar.endField)
                                                ? (_openBlock(), _createElementBlock("div", {
                                                    key: 0,
                                                    class: "col-12 col-sm-6"
                                                  }, [
                                                    _createVNode(_component_m_date_time, {
                                                      modelValue: formProps.fields[_ctx.endName],
                                                      "onUpdate:modelValue": $event => ((formProps.fields[_ctx.endName]) = $event),
                                                      name: _ctx.endName,
                                                      id: _ctx.uid + '_cend',
                                                      type: _ctx.create.dateType,
                                                      label: _ctx.labels.ends
                                                    }, null, 8, ["modelValue", "onUpdate:modelValue", "name", "id", "type", "label"])
                                                  ]))
                                                : _createCommentVNode("", true)
                                            ]),
                                            _createElementVNode("div", { class: "row justify-end q-mt-md" }, [
                                              _createVNode(_component_q_btn, {
                                                unelevated: "",
                                                dense: "",
                                                "no-caps": "",
                                                color: "primary",
                                                type: "submit",
                                                class: "q-px-md m-cal-create-submit",
                                                label: _ctx.labels.create
                                              }, null, 8, ["label"])
                                            ])
                                          ]),
                                          _: 1
                                        }, 8, ["action", "fields-initial", "onSubmitted"]))
                                  ], 64))
                                : _createCommentVNode("", true)
                            ]),
                            _: 1
                          }, 8, ["modelValue", "onUpdate:modelValue", "title"])
                        ], 2))
                      : _createCommentVNode("", true)
                  ], 10, ["onClick"]),
                  (_ctx.peekShown)
                    ? (_openBlock(), _createElementBlock("div", {
                        key: 0,
                        class: "m-peek-sep",
                        role: "separator",
                        "aria-orientation": "vertical",
                        onPointerdown: _ctx.onPeekResize
                      }, null, 40, ["onPointerdown"]))
                    : _createCommentVNode("", true),
                  (_ctx.peekShown)
                    ? (_openBlock(), _createElementBlock("div", {
                        key: 1,
                        class: "m-peek-pane",
                        style: _normalizeStyle({width: _ctx.peekWidth ? _ctx.peekWidth + 'px' : '55%'})
                      }, [
                        _createElementVNode("div", { class: "m-peek-bar row items-center no-wrap" }, [
                          _createVNode(_component_q_space),
                          (_ctx.peekKey)
                            ? (_openBlock(), _createBlock(_component_q_btn, {
                                key: 0,
                                flat: "",
                                dense: "",
                                "no-caps": "",
                                icon: "sym_o_open_in_full",
                                class: "m-peek-full",
                                label: _ctx.labels.openFull,
                                onClick: _ctx.openFull
                              }, null, 8, ["label", "onClick"]))
                            : _createCommentVNode("", true),
                          _createVNode(_component_q_btn, {
                            flat: "",
                            dense: "",
                            round: "",
                            icon: "sym_o_close",
                            class: "m-peek-close",
                            "aria-label": _ctx.labels.close,
                            onClick: $event => (_ctx.peekSelect(''))
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_tooltip, null, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.labels.close), 1)
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["aria-label", "onClick"])
                        ]),
                        (_ctx.peekSrc)
                          ? (_openBlock(), _createBlock(_component_m_dynamic_container, {
                              key: _ctx.peekSrc,
                              id: _ctx.uid + '_peek',
                              url: _ctx.peekSrc
                            }, null, 8, ["id", "url"]))
                          : (_openBlock(), _createElementBlock("div", {
                              key: 1,
                              class: "m-peek-empty m-muted q-pa-md"
                            }, _toDisplayString(_ctx.labels.peekEmpty), 1))
                      ], 4))
                    : _createCommentVNode("", true)
                ], 2)
              ], 10, ["id", "data-view"]))
            }
        } },
        "m-map": { hash: "a563f059", make: function (Vue) {
            const { renderSlot: _renderSlot, resolveDynamicComponent: _resolveDynamicComponent, withCtx: _withCtx, createSlots: _createSlots, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, toDisplayString: _toDisplayString, createElementBlock: _createElementBlock, resolveComponent: _resolveComponent, createVNode: _createVNode, normalizeStyle: _normalizeStyle, renderList: _renderList, Fragment: _Fragment, createElementVNode: _createElementVNode, createTextVNode: _createTextVNode } = Vue

            return function render(_ctx, _cache) {
              const _component_q_spinner = _resolveComponent("q-spinner")

              return (_ctx.view)
                ? (_openBlock(), _createBlock(_resolveDynamicComponent(_ctx.view), {
                    key: 0,
                    ref: "view",
                    id: _ctx.id,
                    config: _ctx.config,
                    "config-url": _ctx.configUrl,
                    height: _ctx.height,
                    pick: _ctx.pick,
                    "library-error": _ctx.libraryError,
                    onPick: $event => (_ctx.$emit('pick', $event)),
                    onSelect: $event => (_ctx.$emit('select', $event)),
                    onViewChange: $event => (_ctx.$emit('view-change', $event)),
                    onEditChange: $event => (_ctx.$emit('edit-change', $event))
                  }, _createSlots({ _: 2 }, [
                    (_ctx.$slots.notice)
                      ? {
                          name: "notice",
                          fn: _withCtx(() => [
                            _renderSlot(_ctx.$slots, "notice")
                          ]),
                          key: "0"
                        }
                      : undefined
                  ]), 1064, ["id", "config", "config-url", "height", "pick", "library-error", "onPick", "onSelect", "onViewChange", "onEditChange"]))
                : (_openBlock(), _createElementBlock("div", {
                    key: 1,
                    class: "m-map m-map-waiting",
                    id: _ctx.id
                  }, [
                    (_ctx.failed)
                      ? (_openBlock(), _createElementBlock("div", {
                          key: 0,
                          class: "m-map-fallback",
                          role: "status"
                        }, _toDisplayString(_ctx.failed), 1))
                      : (_openBlock(), _createElementBlock("div", {
                          key: 1,
                          class: "m-map-frame flex flex-center",
                          style: _normalizeStyle({height: _ctx.frameHeight})
                        }, [
                          _createVNode(_component_q_spinner, { size: "2em" })
                        ], 4)),
                    (_ctx.places.length)
                      ? (_openBlock(), _createElementBlock("ul", {
                          key: 2,
                          class: "m-map-places"
                        }, [
                          (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.places, (place) => {
                            return (_openBlock(), _createElementBlock("li", {
                              key: place.key,
                              class: "m-map-place"
                            }, [
                              _createElementVNode("span", { class: "m-map-place-label" }, _toDisplayString(place.label), 1),
                              _createTextVNode(),
                              _createElementVNode("span", { class: "m-map-place-coordinates" }, _toDisplayString(place.lat.toFixed(5)) + ", " + _toDisplayString(place.lon.toFixed(5)), 1),
                              (place.details)
                                ? (_openBlock(), _createElementBlock("span", {
                                    key: 0,
                                    class: "m-map-place-details"
                                  }, _toDisplayString(place.details), 1))
                                : _createCommentVNode("", true)
                            ]))
                          }), 128))
                        ]))
                      : _createCommentVNode("", true)
                  ], 8, ["id"]))
            }
        } },
        "m-markdown": { hash: "94bdf7ee", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, createVNode: _createVNode, withModifiers: _withModifiers, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, createElementBlock: _createElementBlock, normalizeClass: _normalizeClass } = Vue

            return function render(_ctx, _cache) {
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_m_diagram_zoom = _resolveComponent("m-diagram-zoom")

              return (_openBlock(), _createElementBlock("div", {
                class: _normalizeClass(["m-markdown", {'m-markdown-copyable': _ctx.copyable}]),
                id: _ctx.id,
                onClick: _ctx.onClick
              }, [
                (_ctx.copyable)
                  ? (_openBlock(), _createBlock(_component_q_btn, {
                      key: 0,
                      class: "m-markdown-copy",
                      flat: "",
                      round: "",
                      dense: "",
                      size: "sm",
                      icon: "sym_o_content_copy",
                      "aria-label": _ctx.copyLabel,
                      onClick: _withModifiers(_ctx.copy, ["stop"])
                    }, {
                      default: _withCtx(() => [
                        _createVNode(_component_q_tooltip, null, {
                          default: _withCtx(() => [
                            _createTextVNode(_toDisplayString(_ctx.copyLabel), 1)
                          ]),
                          _: 1
                        })
                      ]),
                      _: 1
                    }, 8, ["aria-label", "onClick"]))
                  : _createCommentVNode("", true),
                (_ctx.failed)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 1,
                      class: "m-markdown-plain"
                    }, _toDisplayString(_ctx.text), 1))
                  : (_openBlock(), _createElementBlock("div", {
                      key: 2,
                      class: "m-markdown-body",
                      innerHTML: _ctx.html
                    }, null, 8, ["innerHTML"])),
                _createVNode(_component_m_diagram_zoom, {
                  modelValue: _ctx.zoom.open,
                  "onUpdate:modelValue": $event => ((_ctx.zoom.open) = $event),
                  source: _ctx.zoom.source,
                  at: _ctx.zoom.at,
                  title: _ctx.zoom.title
                }, null, 8, ["modelValue", "onUpdate:modelValue", "source", "at", "title"])
              ], 10, ["id", "onClick"]))
            }
        } },
        "m-menu-drawer": { hash: "202c9050", make: function (Vue) {
            const { renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, normalizeClass: _normalizeClass, normalizeStyle: _normalizeStyle, withCtx: _withCtx, createBlock: _createBlock, createCommentVNode: _createCommentVNode, createElementVNode: _createElementVNode, withModifiers: _withModifiers, withKeys: _withKeys, createVNode: _createVNode } = Vue

            return function render(_ctx, _cache) {
              const _component_q_item_label = _resolveComponent("q-item-label")
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_m_menu_icon = _resolveComponent("m-menu-icon")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_list = _resolveComponent("q-list")

              return (_openBlock(), _createBlock(_component_q_list, {
                dense: "",
                class: _normalizeClass(["m-drawer", {'m-drawer-mini': _ctx.mini}])
              }, {
                default: _withCtx(() => [
                  (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.shownRows, (row) => {
                    return (_openBlock(), _createElementBlock(_Fragment, {
                      key: row.key
                    }, [
                      (row.caption && !_ctx.mini)
                        ? (_openBlock(), _createBlock(_component_q_item_label, {
                            key: 0,
                            header: "",
                            class: _normalizeClass(["m-drawer-group", {'m-drawer-in-app': row.inApp}]),
                            style: _normalizeStyle(_ctx.rowStyle(row))
                          }, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(row.caption), 1)
                            ]),
                            _: 2
                          }, 1032, ["class", "style"]))
                        : _createCommentVNode("", true),
                      _createVNode(_component_q_item, {
                        to: row.to || undefined,
                        clickable: !!row.to,
                        title: _ctx.mini ? undefined : row.title,
                        onKeydown: _withKeys(_withModifiers(() => {}, ["prevent"]), ["enter"]),
                        class: _normalizeClass(_ctx.rowClass(row)),
                        style: _normalizeStyle(_ctx.rowStyle(row))
                      }, {
                        default: _withCtx(() => [
                          (_ctx.mini || row.kind === 'app' || row.image || row.kind === 'find')
                            ? (_openBlock(), _createBlock(_component_q_item_section, {
                                key: 0,
                                avatar: ""
                              }, {
                                default: _withCtx(() => [
                                  (row.kind === 'find' && !row.image)
                                    ? (_openBlock(), _createBlock(_component_q_icon, {
                                        key: 0,
                                        name: "sym_o_bookmark",
                                        size: "xs"
                                      }))
                                    : (row.image && row.imageType === 'icon')
                                      ? (_openBlock(), _createBlock(_component_m_menu_icon, {
                                          key: 1,
                                          name: row.image,
                                          size: _ctx.iconSize(row)
                                        }, null, 8, ["name", "size"]))
                                      : (row.image)
                                        ? (_openBlock(), _createElementBlock("img", {
                                            key: 2,
                                            src: row.image,
                                            alt: row.title,
                                            height: _ctx.imageHeight(row),
                                            class: "invertible"
                                          }, null, 8, ["src", "alt", "height"]))
                                        : (_openBlock(), _createElementBlock("span", {
                                            key: 3,
                                            class: "m-drawer-letter"
                                          }, _toDisplayString(row.title.charAt(0)), 1))
                                ]),
                                _: 2
                              }, 1024))
                            : _createCommentVNode("", true),
                          (!_ctx.mini)
                            ? (_openBlock(), _createBlock(_component_q_item_section, { key: 1 }, {
                                default: _withCtx(() => [
                                  _createElementVNode("div", { class: "ellipsis" }, _toDisplayString(row.title), 1)
                                ]),
                                _: 2
                              }, 1024))
                            : _createCommentVNode("", true),
                          (_ctx.mini)
                            ? (_openBlock(), _createBlock(_component_q_tooltip, {
                                key: 2,
                                anchor: "center right",
                                self: "center left"
                              }, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(row.title), 1)
                                ]),
                                _: 2
                              }, 1024))
                            : _createCommentVNode("", true)
                        ]),
                        _: 2
                      }, 1032, ["to", "clickable", "title", "onKeydown", "class", "style"])
                    ], 64))
                  }), 128))
                ]),
                _: 1
              }, 8, ["class"]))
            }
        } },
        "m-menu-icon": { hash: "1d47e7c6", make: function (Vue) {
            const { normalizeClass: _normalizeClass, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, resolveComponent: _resolveComponent, createBlock: _createBlock } = Vue

            return function render(_ctx, _cache) {
              const _component_q_icon = _resolveComponent("q-icon")

              return (_ctx.isClass)
                ? (_openBlock(), _createElementBlock("i", {
                    key: 0,
                    class: _normalizeClass(_ctx.name)
                  }, null, 2))
                : (_openBlock(), _createBlock(_component_q_icon, {
                    key: 1,
                    name: _ctx.name,
                    size: _ctx.size
                  }, null, 8, ["name", "size"]))
            }
        } },
        "m-mermaid": { hash: "b855053f", make: function (Vue) {
            const { renderSlot: _renderSlot, createElementVNode: _createElementVNode, resolveComponent: _resolveComponent, createVNode: _createVNode, normalizeStyle: _normalizeStyle, openBlock: _openBlock, createElementBlock: _createElementBlock } = Vue

            return function render(_ctx, _cache) {
              const _component_m_diagram_zoom = _resolveComponent("m-diagram-zoom")

              return (_openBlock(), _createElementBlock("div", {
                class: "mermaid-container",
                style: _normalizeStyle({height:_ctx.height,width:_ctx.width}),
                onClick: _ctx.onClick
              }, [
                _createElementVNode("pre", {
                  ref: "source",
                  style: {"display":"none"}
                }, [
                  _renderSlot(_ctx.$slots, "default")
                ], 512),
                _createElementVNode("div", {
                  ref: "target",
                  class: "m-mermaid-target"
                }, null, 512),
                _createVNode(_component_m_diagram_zoom, {
                  modelValue: _ctx.zoom.open,
                  "onUpdate:modelValue": $event => ((_ctx.zoom.open) = $event),
                  source: _ctx.zoom.source,
                  at: _ctx.zoom.at
                }, null, 8, ["modelValue", "onUpdate:modelValue", "source", "at"])
              ], 12, ["onClick"]))
            }
        } },
        "m-nav-card": { hash: "d60a1261", make: function (Vue) {
            const { resolveComponent: _resolveComponent, createVNode: _createVNode, withCtx: _withCtx, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, resolveDynamicComponent: _resolveDynamicComponent, createElementBlock: _createElementBlock, createElementVNode: _createElementVNode, normalizeClass: _normalizeClass, renderSlot: _renderSlot } = Vue

            return function render(_ctx, _cache) {
              const _component_m_menu_icon = _resolveComponent("m-menu-icon")
              const _component_q_avatar = _resolveComponent("q-avatar")
              const _component_q_card_section = _resolveComponent("q-card-section")
              const _component_q_card = _resolveComponent("q-card")

              return (_openBlock(), _createBlock(_component_q_card, {
                flat: "",
                bordered: "",
                class: _normalizeClass(["m-nav-card column no-wrap", ['m-nav-card-' + _ctx.size, {'m-nav-card-link': !!_ctx.href}]])
              }, {
                default: _withCtx(() => [
                  _createVNode(_component_q_card_section, {
                    class: _normalizeClass(["col row no-wrap q-pa-md", _ctx.large ? 'items-start' : 'items-center'])
                  }, {
                    default: _withCtx(() => [
                      (_ctx.icon)
                        ? (_openBlock(), _createBlock(_component_q_avatar, {
                            key: 0,
                            rounded: "",
                            size: _ctx.avatarSize,
                            class: "m-nav-card-avatar q-mr-md"
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_m_menu_icon, {
                                name: _ctx.icon,
                                size: _ctx.iconSize
                              }, null, 8, ["name", "size"])
                            ]),
                            _: 1
                          }, 8, ["size"]))
                        : _createCommentVNode("", true),
                      _createElementVNode("div", { class: "col m-nav-card-body" }, [
                        (_openBlock(), _createBlock(_resolveDynamicComponent(_ctx.wrapper), {
                          href: _ctx.href || undefined,
                          class: "m-nav-card-title text-subtitle1 text-weight-medium"
                        }, {
                          default: _withCtx(() => [
                            _createTextVNode(_toDisplayString(_ctx.title), 1)
                          ]),
                          _: 1
                        }, 8, ["href"])),
                        (_ctx.text)
                          ? (_openBlock(), _createElementBlock("div", {
                              key: 0,
                              class: "text-caption m-muted m-nav-card-text"
                            }, _toDisplayString(_ctx.text), 1))
                          : _createCommentVNode("", true)
                      ])
                    ]),
                    _: 1
                  }, 8, ["class"]),
                  (_ctx.$slots.default)
                    ? (_openBlock(), _createElementBlock("div", {
                        key: 0,
                        class: "m-nav-card-links row items-center q-px-md q-pb-sm"
                      }, [
                        _renderSlot(_ctx.$slots, "default")
                      ]))
                    : _createCommentVNode("", true)
                ]),
                _: 3
              }, 8, ["class"]))
            }
        } },
        "m-number-card": { hash: "3dd0e8f", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, normalizeClass: _normalizeClass, resolveComponent: _resolveComponent, createVNode: _createVNode, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, createBlock: _createBlock, withCtx: _withCtx, resolveDynamicComponent: _resolveDynamicComponent } = Vue

            return function render(_ctx, _cache) {
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_m_menu_icon = _resolveComponent("m-menu-icon")
              const _component_q_card_section = _resolveComponent("q-card-section")
              const _component_q_card = _resolveComponent("q-card")

              return (_openBlock(), _createBlock(_resolveDynamicComponent(_ctx.wrapper), {
                href: _ctx.href || undefined,
                class: _normalizeClass(["m-number-card-wrap", {'m-number-card-link': !!_ctx.href}])
              }, {
                default: _withCtx(() => [
                  _createVNode(_component_q_card, {
                    flat: "",
                    bordered: "",
                    class: _normalizeClass(["m-number-card", 'm-number-card-' + _ctx.size])
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_card_section, { class: "row no-wrap items-start q-pa-md" }, {
                        default: _withCtx(() => [
                          _createElementVNode("div", { class: "col m-number-card-body" }, [
                            _createElementVNode("div", {
                              class: "text-overline m-number-card-title ellipsis",
                              title: _ctx.title
                            }, _toDisplayString(_ctx.title), 9, ["title"]),
                            _createElementVNode("div", {
                              class: _normalizeClass(["m-number-card-value", _ctx.valueClass])
                            }, _toDisplayString(_ctx.shownValue), 3),
                            (_ctx.deltaInfo)
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 0,
                                  class: _normalizeClass(["text-caption row no-wrap items-center m-number-card-delta", _ctx.deltaClass])
                                }, [
                                  _createVNode(_component_q_icon, {
                                    name: _ctx.deltaInfo.icon,
                                    size: "xs",
                                    class: "q-mr-xs"
                                  }, null, 8, ["name"]),
                                  _createElementVNode("span", null, _toDisplayString(_ctx.delta), 1)
                                ], 2))
                              : _createCommentVNode("", true),
                            (_ctx.sparkPath)
                              ? (_openBlock(), _createElementBlock("svg", {
                                  key: 1,
                                  class: "m-number-card-spark",
                                  viewBox: "0 0 100 24",
                                  preserveAspectRatio: "none",
                                  "aria-hidden": "true"
                                }, [
                                  _createElementVNode("path", {
                                    d: _ctx.sparkPath,
                                    fill: "none",
                                    stroke: "currentColor",
                                    "stroke-width": "1.5",
                                    "vector-effect": "non-scaling-stroke"
                                  }, null, 8, ["d"])
                                ]))
                              : _createCommentVNode("", true)
                          ]),
                          (_ctx.icon)
                            ? (_openBlock(), _createBlock(_component_m_menu_icon, {
                                key: 0,
                                name: _ctx.icon,
                                size: "sm",
                                class: "m-number-card-icon"
                              }, null, 8, ["name"]))
                            : _createCommentVNode("", true)
                        ]),
                        _: 1
                      })
                    ]),
                    _: 1
                  }, 8, ["class"])
                ]),
                _: 1
              }, 8, ["href", "class"]))
            }
        } },
        "m-page-refresh": { hash: "6846ad46", make: function (Vue) {
            const { openBlock: _openBlock, createElementBlock: _createElementBlock } = Vue

            return function render(_ctx, _cache) {
              return (_openBlock(), _createElementBlock("span", {
                class: "m-page-refresh",
                hidden: ""
              }))
            }
        } },
        "m-push-item": { hash: "599d267d", make: function (Vue) {
            const { resolveComponent: _resolveComponent, createVNode: _createVNode, withCtx: _withCtx, toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode } = Vue

            return function render(_ctx, _cache) {
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item_label = _resolveComponent("q-item-label")
              const _component_q_toggle = _resolveComponent("q-toggle")
              const _component_q_item = _resolveComponent("q-item")

              return (_ctx.push.permission !== '')
                ? (_openBlock(), _createBlock(_component_q_item, {
                    key: 0,
                    id: "m-account-push",
                    tag: "label",
                    clickable: ""
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_item_section, { avatar: "" }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_icon, { name: "notifications_active" })
                        ]),
                        _: 1
                      }),
                      _createVNode(_component_q_item_section, null, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_item_label, null, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.title), 1)
                            ]),
                            _: 1
                          }),
                          (_ctx.caption)
                            ? (_openBlock(), _createBlock(_component_q_item_label, {
                                key: 0,
                                caption: ""
                              }, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.caption), 1)
                                ]),
                                _: 1
                              }))
                            : _createCommentVNode("", true)
                        ]),
                        _: 1
                      }),
                      _createVNode(_component_q_item_section, { side: "" }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_toggle, {
                            dense: "",
                            "model-value": _ctx.on,
                            disable: _ctx.push.busy || _ctx.push.permission === 'denied',
                            "onUpdate:modelValue": _ctx.toggle
                          }, null, 8, ["model-value", "disable", "onUpdate:modelValue"])
                        ]),
                        _: 1
                      })
                    ]),
                    _: 1
                  }))
                : _createCommentVNode("", true)
            }
        } },
        "m-qapps-root": { hash: "5ac643a1", make: function (Vue) {
            const { resolveComponent: _resolveComponent, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, createElementBlock: _createElementBlock, toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, withCtx: _withCtx, createVNode: _createVNode, renderList: _renderList, Fragment: _Fragment, withModifiers: _withModifiers, withKeys: _withKeys, resolveDirective: _resolveDirective, withDirectives: _withDirectives, normalizeClass: _normalizeClass, createElementVNode: _createElementVNode, resolveDynamicComponent: _resolveDynamicComponent, vShow: _vShow } = Vue

            return function render(_ctx, _cache) {
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_m_menu_icon = _resolveComponent("m-menu-icon")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_separator = _resolveComponent("q-separator")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_menu = _resolveComponent("q-menu")
              const _component_q_toolbar_title = _resolveComponent("q-toolbar-title")
              const _component_q_breadcrumbs_el = _resolveComponent("q-breadcrumbs-el")
              const _component_q_breadcrumbs = _resolveComponent("q-breadcrumbs")
              const _component_q_space = _resolveComponent("q-space")
              const _component_q_chip = _resolveComponent("q-chip")
              const _component_q_badge = _resolveComponent("q-badge")
              const _component_m_dynamic_dialog = _resolveComponent("m-dynamic-dialog")
              const _component_q_item_label = _resolveComponent("q-item-label")
              const _component_m_avatar = _resolveComponent("m-avatar")
              const _component_m_user_status_menu = _resolveComponent("m-user-status-menu")
              const _component_m_push_item = _resolveComponent("m-push-item")
              const _component_q_toggle = _resolveComponent("q-toggle")
              const _component_m_terminal_button = _resolveComponent("m-terminal-button")
              const _component_m_assist_button = _resolveComponent("m-assist-button")
              const _component_q_toolbar = _resolveComponent("q-toolbar")
              const _component_q_header = _resolveComponent("q-header")
              const _component_m_menu_drawer = _resolveComponent("m-menu-drawer")
              const _component_q_scroll_area = _resolveComponent("q-scroll-area")
              const _component_q_drawer = _resolveComponent("q-drawer")
              const _component_m_shell_assist = _resolveComponent("m-shell-assist")
              const _component_m_subscreens_active = _resolveComponent("m-subscreens-active")
              const _component_q_page = _resolveComponent("q-page")
              const _component_m_assist_canvas = _resolveComponent("m-assist-canvas")
              const _component_m_shell_tray = _resolveComponent("m-shell-tray")
              const _component_m_call_dock = _resolveComponent("m-call-dock")
              const _component_q_page_container = _resolveComponent("q-page-container")
              const _component_q_footer = _resolveComponent("q-footer")
              const _component_q_layout = _resolveComponent("q-layout")
              const _component_m_float_layer = _resolveComponent("m-float-layer")
              const _component_m_float_screens = _resolveComponent("m-float-screens")
              const _component_m_terminal_copy = _resolveComponent("m-terminal-copy")
              const _component_m_terminal_floats = _resolveComponent("m-terminal-floats")
              const _component_m_text_line = _resolveComponent("m-text-line")
              const _component_q_form = _resolveComponent("q-form")
              const _component_m_dialog = _resolveComponent("m-dialog")
              const _component_m_shell_palette = _resolveComponent("m-shell-palette")
              const _component_m_shell_quick_create = _resolveComponent("m-shell-quick-create")
              const _component_m_shell_keys = _resolveComponent("m-shell-keys")
              const _component_m_appearance_dialog = _resolveComponent("m-appearance-dialog")
              const _component_m_user_status_dialog = _resolveComponent("m-user-status-dialog")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_openBlock(), _createElementBlock(_Fragment, null, [
                _createVNode(_component_q_layout, { view: "hHh LpR fFf" }, {
                  default: _withCtx(() => [
                    _createVNode(_component_q_header, {
                      bordered: "",
                      id: "top"
                    }, {
                      default: _withCtx(() => [
                        _createVNode(_component_q_toolbar, { dense: "" }, {
                          default: _withCtx(() => [
                            (!_ctx.handheld)
                              ? (_openBlock(), _createBlock(_component_q_btn, {
                                  key: 0,
                                  flat: "",
                                  round: "",
                                  dense: "",
                                  icon: "menu",
                                  "aria-label": _ctx.labels.menu,
                                  onClick: $event => (_ctx.toggleLeftOpen())
                                }, null, 8, ["aria-label", "onClick"]))
                              : _createCommentVNode("", true),
                            (!_ctx.handheld)
                              ? (_openBlock(), _createBlock(_component_q_btn, {
                                  key: 1,
                                  flat: "",
                                  dense: "",
                                  "no-caps": "",
                                  id: "m-launcher",
                                  class: "q-mx-xs",
                                  "aria-label": _ctx.labels.allApplications,
                                  onClick: $event => (_ctx.setUrl(_ctx.linkBasePath + '/AppList'))
                                }, {
                                  default: _withCtx(() => [
                                    (_ctx.shell.logoUrl)
                                      ? (_openBlock(), _createElementBlock("img", {
                                          key: 0,
                                          src: _ctx.shell.logoUrl,
                                          alt: "",
                                          height: "28"
                                        }, null, 8, ["src"]))
                                      : (_openBlock(), _createBlock(_component_q_icon, {
                                          key: 1,
                                          name: "sym_o_apps"
                                        })),
                                    _createVNode(_component_q_tooltip, null, {
                                      default: _withCtx(() => [
                                        _createTextVNode(_toDisplayString(_ctx.labels.allApplications), 1)
                                      ]),
                                      _: 1
                                    })
                                  ]),
                                  _: 1
                                }, 8, ["aria-label", "onClick"]))
                              : _createCommentVNode("", true),
                            (_ctx.appScreenMenu)
                              ? (_openBlock(), _createBlock(_component_q_btn, {
                                  key: 2,
                                  flat: "",
                                  dense: "",
                                  "no-caps": "",
                                  id: "m-app-screens",
                                  class: _normalizeClass(["m-app-screens text-weight-medium", _ctx.handheld ? '' : 'gt-xs'])
                                }, {
                                  default: _withCtx(() => [
                                    _createTextVNode(_toDisplayString(_ctx.headerTitle), 1),
                                    _createVNode(_component_q_icon, {
                                      name: "arrow_drop_down",
                                      size: "xs"
                                    }),
                                    _createVNode(_component_q_menu, {
                                      anchor: "bottom left",
                                      self: "top left"
                                    }, {
                                      default: _withCtx(() => [
                                        _createVNode(_component_q_list, {
                                          dense: "",
                                          style: {"min-width":"200px"}
                                        }, {
                                          default: _withCtx(() => [
                                            (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.appScreenMenu.subscreens, (subscreen) => {
                                              return _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                                key: subscreen.name,
                                                clickable: "",
                                                active: subscreen.active,
                                                "active-class": "text-primary text-weight-medium",
                                                to: subscreen.pathWithParams,
                                                onKeydown: _withKeys(_withModifiers(() => {}, ["prevent"]), ["enter"])
                                              }, {
                                                default: _withCtx(() => [
                                                  _createVNode(_component_q_item_section, { avatar: "" }, {
                                                    default: _withCtx(() => [
                                                      (subscreen.image && subscreen.imageType === 'icon')
                                                        ? (_openBlock(), _createBlock(_component_m_menu_icon, {
                                                            key: 0,
                                                            name: subscreen.image,
                                                            size: "xs"
                                                          }, null, 8, ["name"]))
                                                        : (subscreen.image)
                                                          ? (_openBlock(), _createElementBlock("img", {
                                                              key: 1,
                                                              src: subscreen.image,
                                                              alt: subscreen.title,
                                                              width: "18",
                                                              class: "invertible"
                                                            }, null, 8, ["src", "alt"]))
                                                          : (_openBlock(), _createBlock(_component_q_icon, {
                                                              key: 2,
                                                              name: "chevron_right",
                                                              size: "xs"
                                                            }))
                                                    ]),
                                                    _: 2
                                                  }, 1024),
                                                  _createVNode(_component_q_item_section, null, {
                                                    default: _withCtx(() => [
                                                      _createTextVNode(_toDisplayString(subscreen.title), 1)
                                                    ]),
                                                    _: 2
                                                  }, 1024)
                                                ]),
                                                _: 2
                                              }, 1032, ["active", "to", "onKeydown"])), [
                                                [_directive_close_popup]
                                              ])
                                            }), 128)),
                                            (_ctx.canFloatScreen)
                                              ? (_openBlock(), _createElementBlock(_Fragment, { key: 0 }, [
                                                  _createVNode(_component_q_separator),
                                                  _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                                    clickable: "",
                                                    id: "m-screen-float",
                                                    onClick: $event => (_ctx.openScreenWindow())
                                                  }, {
                                                    default: _withCtx(() => [
                                                      _createVNode(_component_q_item_section, { avatar: "" }, {
                                                        default: _withCtx(() => [
                                                          _createVNode(_component_q_icon, {
                                                            name: "sym_o_open_in_new",
                                                            size: "xs"
                                                          })
                                                        ]),
                                                        _: 1
                                                      }),
                                                      _createVNode(_component_q_item_section, null, {
                                                        default: _withCtx(() => [
                                                          _createTextVNode(_toDisplayString(_ctx.labels.openInWindow), 1)
                                                        ]),
                                                        _: 1
                                                      })
                                                    ]),
                                                    _: 1
                                                  }, 8, ["onClick"])), [
                                                    [_directive_close_popup]
                                                  ])
                                                ], 64))
                                              : _createCommentVNode("", true)
                                          ]),
                                          _: 1
                                        })
                                      ]),
                                      _: 1
                                    })
                                  ]),
                                  _: 1
                                }, 8, ["class"]))
                              : (_ctx.headerTitle)
                                ? (_openBlock(), _createBlock(_component_q_toolbar_title, {
                                    key: 3,
                                    shrink: "",
                                    class: _normalizeClass(["text-subtitle1 text-weight-medium q-pr-sm", _ctx.handheld ? '' : 'gt-xs'])
                                  }, {
                                    default: _withCtx(() => [
                                      _createTextVNode(_toDisplayString(_ctx.headerTitle), 1)
                                    ]),
                                    _: 1
                                  }, 8, ["class"]))
                                : _createCommentVNode("", true),
                            (!_ctx.handheld)
                              ? (_openBlock(), _createBlock(_component_q_breadcrumbs, {
                                  key: 4,
                                  id: "m-breadcrumbs",
                                  class: "gt-xs",
                                  gutter: "xs",
                                  "separator-color": "grey-5",
                                  "active-color": "grey-8"
                                }, {
                                  default: _withCtx(() => [
                                    (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.navMenuList, (navMenuItem, menuIndex) => {
                                      return (_openBlock(), _createElementBlock(_Fragment, {
                                        key: navMenuItem.path || menuIndex
                                      }, [
                                        (menuIndex >= _ctx.breadcrumbStart && (menuIndex === _ctx.navMenuList.length - 1 || _ctx.navMenuList[menuIndex + 1].title !== navMenuItem.title))
                                          ? (_openBlock(), _createElementBlock(_Fragment, { key: 0 }, [
                                              (menuIndex === _ctx.navMenuList.length - 1)
                                                ? (_openBlock(), _createBlock(_component_q_breadcrumbs_el, {
                                                    key: 0,
                                                    label: navMenuItem.title,
                                                    class: "text-weight-medium"
                                                  }, null, 8, ["label"]))
                                                : (navMenuItem.subscreens && navMenuItem.subscreens.length && !navMenuItem.hasTabMenu)
                                                  ? (_openBlock(), _createBlock(_component_q_breadcrumbs_el, { key: 1 }, {
                                                      default: _withCtx(() => [
                                                        _createVNode(_component_q_btn, {
                                                          flat: "",
                                                          dense: "",
                                                          "no-caps": "",
                                                          class: "m-breadcrumb-menu"
                                                        }, {
                                                          default: _withCtx(() => [
                                                            _createTextVNode(_toDisplayString(navMenuItem.title), 1),
                                                            _createVNode(_component_q_icon, {
                                                              name: "arrow_drop_down",
                                                              size: "xs"
                                                            }),
                                                            _createVNode(_component_q_menu, {
                                                              anchor: "bottom left",
                                                              self: "top left"
                                                            }, {
                                                              default: _withCtx(() => [
                                                                _createVNode(_component_q_list, {
                                                                  dense: "",
                                                                  style: {"min-width":"200px"}
                                                                }, {
                                                                  default: _withCtx(() => [
                                                                    (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(navMenuItem.subscreens, (subscreen) => {
                                                                      return _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                                                        key: subscreen.name,
                                                                        clickable: "",
                                                                        active: subscreen.active,
                                                                        "active-class": "text-primary text-weight-medium",
                                                                        to: subscreen.pathWithParams,
                                                                        onKeydown: _withKeys(_withModifiers(() => {}, ["prevent"]), ["enter"])
                                                                      }, {
                                                                        default: _withCtx(() => [
                                                                          _createVNode(_component_q_item_section, { avatar: "" }, {
                                                                            default: _withCtx(() => [
                                                                              (subscreen.image && subscreen.imageType === 'icon')
                                                                                ? (_openBlock(), _createBlock(_component_m_menu_icon, {
                                                                                    key: 0,
                                                                                    name: subscreen.image,
                                                                                    size: "xs"
                                                                                  }, null, 8, ["name"]))
                                                                                : (subscreen.image)
                                                                                  ? (_openBlock(), _createElementBlock("img", {
                                                                                      key: 1,
                                                                                      src: subscreen.image,
                                                                                      alt: subscreen.title,
                                                                                      width: "18",
                                                                                      class: "invertible"
                                                                                    }, null, 8, ["src", "alt"]))
                                                                                  : (_openBlock(), _createBlock(_component_q_icon, {
                                                                                      key: 2,
                                                                                      name: "chevron_right",
                                                                                      size: "xs"
                                                                                    }))
                                                                            ]),
                                                                            _: 2
                                                                          }, 1024),
                                                                          _createVNode(_component_q_item_section, null, {
                                                                            default: _withCtx(() => [
                                                                              _createTextVNode(_toDisplayString(subscreen.title), 1)
                                                                            ]),
                                                                            _: 2
                                                                          }, 1024)
                                                                        ]),
                                                                        _: 2
                                                                      }, 1032, ["active", "to", "onKeydown"])), [
                                                                        [_directive_close_popup]
                                                                      ])
                                                                    }), 128))
                                                                  ]),
                                                                  _: 2
                                                                }, 1024)
                                                              ]),
                                                              _: 2
                                                            }, 1024)
                                                          ]),
                                                          _: 2
                                                        }, 1024)
                                                      ]),
                                                      _: 2
                                                    }, 1024))
                                                  : (_openBlock(), _createBlock(_component_q_breadcrumbs_el, {
                                                      key: 2,
                                                      label: navMenuItem.title,
                                                      to: _ctx.getNavHref(menuIndex)
                                                    }, null, 8, ["label", "to"]))
                                            ], 64))
                                          : _createCommentVNode("", true)
                                      ], 64))
                                    }), 128))
                                  ]),
                                  _: 1
                                }))
                              : _createCommentVNode("", true),
                            (_ctx.recordWalkText)
                              ? (_openBlock(), _createElementBlock("span", {
                                  key: 5,
                                  id: "m-record-walk",
                                  class: "m-record-walk row no-wrap items-center q-ml-sm"
                                }, [
                                  _createVNode(_component_q_btn, {
                                    flat: "",
                                    dense: "",
                                    round: "",
                                    size: "sm",
                                    icon: "chevron_left",
                                    "aria-label": _ctx.labels.recordPrevious,
                                    "aria-keyshortcuts": "[",
                                    onClick: $event => (_ctx.stepRecord(-1))
                                  }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_tooltip, null, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(_ctx.labels.recordPrevious) + " [", 1)
                                        ]),
                                        _: 1
                                      })
                                    ]),
                                    _: 1
                                  }, 8, ["aria-label", "onClick"]),
                                  _createElementVNode("span", {
                                    class: "m-record-walk-text",
                                    "aria-live": "polite"
                                  }, _toDisplayString(_ctx.recordWalkText), 1),
                                  _createVNode(_component_q_btn, {
                                    flat: "",
                                    dense: "",
                                    round: "",
                                    size: "sm",
                                    icon: "chevron_right",
                                    "aria-label": _ctx.labels.recordNext,
                                    "aria-keyshortcuts": "]",
                                    onClick: $event => (_ctx.stepRecord(1))
                                  }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_tooltip, null, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(_ctx.labels.recordNext) + " ]", 1)
                                        ]),
                                        _: 1
                                      })
                                    ]),
                                    _: 1
                                  }, 8, ["aria-label", "onClick"])
                                ]))
                              : _createCommentVNode("", true),
                            _createVNode(_component_q_space),
                            (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.shellIndicatorList, (indicator) => {
                              return (_openBlock(), _createBlock(_component_q_chip, {
                                key: indicator.key,
                                id: 'm-indicator-' + indicator.key,
                                dense: "",
                                square: "",
                                clickable: "",
                                class: "m-shell-indicator q-mx-xs",
                                color: indicator.tone,
                                "text-color": "white",
                                icon: indicator.icon,
                                "aria-label": indicator.text,
                                onClick: $event => (_ctx.indicatorClick(indicator))
                              }, {
                                default: _withCtx(() => [
                                  _createElementVNode("span", { class: "m-shell-indicator-label gt-xs" }, _toDisplayString(indicator.text), 1),
                                  _createVNode(_component_q_tooltip, null, {
                                    default: _withCtx(() => [
                                      _createTextVNode(_toDisplayString(indicator.title ? indicator.text + ': ' + indicator.title : indicator.text), 1)
                                    ]),
                                    _: 2
                                  }, 1024)
                                ]),
                                _: 2
                              }, 1032, ["id", "color", "icon", "aria-label", "onClick"]))
                            }), 128)),
                            (!_ctx.handheld)
                              ? (_openBlock(), _createElementBlock(_Fragment, { key: 6 }, [
                                  _createVNode(_component_q_btn, {
                                    flat: "",
                                    dense: "",
                                    "no-caps": "",
                                    id: "m-search",
                                    icon: "sym_o_search",
                                    "aria-label": _ctx.labels.search,
                                    round: !_ctx.$q.screen.gt.sm,
                                    label: _ctx.$q.screen.gt.sm ? _ctx.labels.search : undefined,
                                    onClick: $event => (_ctx.openPalette())
                                  }, {
                                    default: _withCtx(() => [
                                      (_ctx.$q.screen.gt.sm)
                                        ? (_openBlock(), _createElementBlock("span", {
                                            key: 0,
                                            class: "m-kbd q-ml-sm"
                                          }, _toDisplayString(_ctx.paletteKeyHint), 1))
                                        : _createCommentVNode("", true),
                                      _createVNode(_component_q_tooltip, null, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(_ctx.labels.search) + " (" + _toDisplayString(_ctx.paletteKeyHint) + ")", 1)
                                        ]),
                                        _: 1
                                      })
                                    ]),
                                    _: 1
                                  }, 8, ["aria-label", "round", "label", "onClick"]),
                                  (_ctx.quickCreateItems.length)
                                    ? (_openBlock(), _createBlock(_component_q_btn, {
                                        key: 0,
                                        flat: "",
                                        round: "",
                                        dense: "",
                                        id: "m-quick-create-menu",
                                        icon: "sym_o_add",
                                        "aria-label": _ctx.labels.quickCreate
                                      }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_tooltip, null, {
                                            default: _withCtx(() => [
                                              _createTextVNode(_toDisplayString(_ctx.labels.quickCreate), 1)
                                            ]),
                                            _: 1
                                          }),
                                          _createVNode(_component_q_menu, {
                                            anchor: "bottom right",
                                            self: "top right"
                                          }, {
                                            default: _withCtx(() => [
                                              _createVNode(_component_q_list, {
                                                dense: "",
                                                style: {"min-width":"220px"}
                                              }, {
                                                default: _withCtx(() => [
                                                  (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.quickCreateItems, (item) => {
                                                    return _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                                      key: item.key,
                                                      clickable: "",
                                                      onClick: $event => (_ctx.openQuickCreate(item))
                                                    }, {
                                                      default: _withCtx(() => [
                                                        _createVNode(_component_q_item_section, { avatar: "" }, {
                                                          default: _withCtx(() => [
                                                            _createVNode(_component_m_menu_icon, {
                                                              name: item.icon || 'sym_o_add',
                                                              size: "xs"
                                                            }, null, 8, ["name"])
                                                          ]),
                                                          _: 2
                                                        }, 1024),
                                                        _createVNode(_component_q_item_section, null, {
                                                          default: _withCtx(() => [
                                                            _createTextVNode(_toDisplayString(item.label), 1)
                                                          ]),
                                                          _: 2
                                                        }, 1024)
                                                      ]),
                                                      _: 2
                                                    }, 1032, ["onClick"])), [
                                                      [_directive_close_popup]
                                                    ])
                                                  }), 128))
                                                ]),
                                                _: 1
                                              })
                                            ]),
                                            _: 1
                                          })
                                        ]),
                                        _: 1
                                      }, 8, ["aria-label"]))
                                    : _createCommentVNode("", true),
                                  (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.headerCounters, (counter) => {
                                    return (_openBlock(), _createElementBlock(_Fragment, {
                                      key: counter.key
                                    }, [
                                      (counter.dividerBefore)
                                        ? (_openBlock(), _createBlock(_component_q_separator, {
                                            key: 0,
                                            vertical: "",
                                            inset: "",
                                            class: "q-mx-xs m-header-divider"
                                          }))
                                        : _createCommentVNode("", true),
                                      _createVNode(_component_q_btn, {
                                        flat: "",
                                        round: "",
                                        dense: "",
                                        id: 'm-counter-' + counter.key,
                                        icon: counter.icon,
                                        "aria-label": counter.label,
                                        class: _normalizeClass({'text-primary': counter.tray && ((_ctx.trayOpen && (counter.any || _ctx.trayTab === counter.key)) || _ctx.trayFloatShown(counter.key))}),
                                        onClick: $event => (counter.tray ? _ctx.toggleTray(counter.any ? null : counter.key) : _ctx.setUrl(counter.url))
                                      }, {
                                        default: _withCtx(() => [
                                          (_ctx.counterCount(counter))
                                            ? (_openBlock(), _createBlock(_component_q_badge, {
                                                key: 0,
                                                floating: "",
                                                rounded: "",
                                                color: "negative"
                                              }, {
                                                default: _withCtx(() => [
                                                  _createTextVNode(_toDisplayString(_ctx.counterText(counter)), 1)
                                                ]),
                                                _: 2
                                              }, 1024))
                                            : _createCommentVNode("", true),
                                          (counter.key === 'chat' && _ctx.myPresence)
                                            ? (_openBlock(), _createElementBlock("span", {
                                                key: 1,
                                                class: _normalizeClass(["m-avatar-presence m-shell-presence", 'm-presence-' + _ctx.myPresence])
                                              }, null, 2))
                                            : _createCommentVNode("", true),
                                          _createVNode(_component_q_tooltip, null, {
                                            default: _withCtx(() => [
                                              _createTextVNode(_toDisplayString(counter.label), 1)
                                            ]),
                                            _: 2
                                          }, 1024)
                                        ]),
                                        _: 2
                                      }, 1032, ["id", "icon", "aria-label", "class", "onClick"])
                                    ], 64))
                                  }), 128)),
                                  (_openBlock(), _createBlock(_resolveDynamicComponent(_ctx.qzVue), { ref: "qzVue" }, null, 512)),
                                  (_ctx.documentMenuList.length)
                                    ? (_openBlock(), _createBlock(_component_q_btn, {
                                        key: 1,
                                        flat: "",
                                        round: "",
                                        dense: "",
                                        icon: "help_outline",
                                        "aria-label": _ctx.labels.documentation
                                      }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_tooltip, null, {
                                            default: _withCtx(() => [
                                              _createTextVNode(_toDisplayString(_ctx.labels.documentation), 1)
                                            ]),
                                            _: 1
                                          }),
                                          _createVNode(_component_q_menu, null, {
                                            default: _withCtx(() => [
                                              _createVNode(_component_q_list, {
                                                dense: "",
                                                style: {"min-width":"200px"}
                                              }, {
                                                default: _withCtx(() => [
                                                  (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.documentMenuList, (screenDoc) => {
                                                    return (_openBlock(), _createBlock(_component_q_item, {
                                                      key: screenDoc.path + '#' + screenDoc.index
                                                    }, {
                                                      default: _withCtx(() => [
                                                        _createVNode(_component_q_item_section, null, {
                                                          default: _withCtx(() => [
                                                            _createVNode(_component_m_dynamic_dialog, {
                                                              url: screenDoc.path + '/screenDoc?docIndex=' + screenDoc.index,
                                                              "button-text": screenDoc.title,
                                                              title: screenDoc.title
                                                            }, null, 8, ["url", "button-text", "title"])
                                                          ]),
                                                          _: 2
                                                        }, 1024)
                                                      ]),
                                                      _: 2
                                                    }, 1024))
                                                  }), 128))
                                                ]),
                                                _: 1
                                              })
                                            ]),
                                            _: 1
                                          })
                                        ]),
                                        _: 1
                                      }, 8, ["aria-label"]))
                                    : _createCommentVNode("", true),
                                  (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.navPlugins, (navPlugin) => {
                                    return (_openBlock(), _createBlock(_resolveDynamicComponent(navPlugin)))
                                  }), 256)),
                                  (!_ctx.shellValues.trayNotifications)
                                    ? (_openBlock(), _createBlock(_component_q_btn, {
                                        key: 2,
                                        flat: "",
                                        round: "",
                                        dense: "",
                                        icon: "notifications",
                                        "aria-label": _ctx.labels.notifyHistory
                                      }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_tooltip, null, {
                                            default: _withCtx(() => [
                                              _createTextVNode(_toDisplayString(_ctx.labels.notifyHistory), 1)
                                            ]),
                                            _: 1
                                          }),
                                          _createVNode(_component_q_menu, null, {
                                            default: _withCtx(() => [
                                              _createVNode(_component_q_list, {
                                                dense: "",
                                                separator: "",
                                                style: {"min-width":"320px","max-width":"440px"}
                                              }, {
                                                default: _withCtx(() => [
                                                  (!_ctx.notifyHistoryList.length)
                                                    ? (_openBlock(), _createBlock(_component_q_item, { key: 0 }, {
                                                        default: _withCtx(() => [
                                                          _createVNode(_component_q_item_section, { class: "m-muted" }, {
                                                            default: _withCtx(() => [
                                                              _createTextVNode(_toDisplayString(_ctx.labels.notifyHistory), 1)
                                                            ]),
                                                            _: 1
                                                          })
                                                        ]),
                                                        _: 1
                                                      }))
                                                    : _createCommentVNode("", true),
                                                  (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.notifyHistoryList, (histItem, histIndex) => {
                                                    return (_openBlock(), _createBlock(_component_q_item, {
                                                      key: histIndex,
                                                      clickable: !!histItem.link,
                                                      onClick: $event => (histItem.link && _ctx.moqui.openLink(histItem.link))
                                                    }, {
                                                      default: _withCtx(() => [
                                                        _createVNode(_component_q_item_section, { avatar: "" }, {
                                                          default: _withCtx(() => [
                                                            _createVNode(_component_q_icon, {
                                                              name: _ctx.notifyIcon(histItem.type),
                                                              color: _ctx.getQuasarColor(histItem.type) || 'info'
                                                            }, null, 8, ["name", "color"])
                                                          ]),
                                                          _: 2
                                                        }, 1024),
                                                        _createVNode(_component_q_item_section, null, {
                                                          default: _withCtx(() => [
                                                            _createVNode(_component_q_item_label, null, {
                                                              default: _withCtx(() => [
                                                                _createTextVNode(_toDisplayString(histItem.message), 1)
                                                              ]),
                                                              _: 2
                                                            }, 1024),
                                                            _createVNode(_component_q_item_label, { caption: "" }, {
                                                              default: _withCtx(() => [
                                                                _createTextVNode(_toDisplayString(histItem.time), 1)
                                                              ]),
                                                              _: 2
                                                            }, 1024)
                                                          ]),
                                                          _: 2
                                                        }, 1024)
                                                      ]),
                                                      _: 2
                                                    }, 1032, ["clickable", "onClick"]))
                                                  }), 128))
                                                ]),
                                                _: 1
                                              })
                                            ]),
                                            _: 1
                                          })
                                        ]),
                                        _: 1
                                      }, 8, ["aria-label"]))
                                    : _createCommentVNode("", true)
                                ], 64))
                              : _createCommentVNode("", true),
                            _createVNode(_component_q_btn, {
                              flat: "",
                              round: "",
                              dense: "",
                              id: "m-account",
                              "aria-label": _ctx.userFullName || _ctx.labels.account
                            }, {
                              default: _withCtx(() => [
                                _createVNode(_component_m_avatar, {
                                  name: _ctx.userFullName || _ctx.username,
                                  "user-id": _ctx.userId,
                                  size: "28px"
                                }, null, 8, ["name", "user-id"]),
                                _createVNode(_component_q_tooltip, null, {
                                  default: _withCtx(() => [
                                    _createTextVNode(_toDisplayString(_ctx.userFullName || _ctx.labels.account), 1)
                                  ]),
                                  _: 1
                                }),
                                _createVNode(_component_q_menu, null, {
                                  default: _withCtx(() => [
                                    _createVNode(_component_q_list, { style: {"min-width":"240px"} }, {
                                      default: _withCtx(() => [
                                        (!_ctx.chatStatus && (_ctx.userFullName || _ctx.username))
                                          ? (_openBlock(), _createBlock(_component_q_item, { key: 0 }, {
                                              default: _withCtx(() => [
                                                _createVNode(_component_q_item_section, null, {
                                                  default: _withCtx(() => [
                                                    _createVNode(_component_q_item_label, { class: "text-weight-medium" }, {
                                                      default: _withCtx(() => [
                                                        _createTextVNode(_toDisplayString(_ctx.userFullName || _ctx.username), 1)
                                                      ]),
                                                      _: 1
                                                    }),
                                                    (_ctx.userFullName)
                                                      ? (_openBlock(), _createBlock(_component_q_item_label, {
                                                          key: 0,
                                                          caption: ""
                                                        }, {
                                                          default: _withCtx(() => [
                                                            _createTextVNode(_toDisplayString(_ctx.username), 1)
                                                          ]),
                                                          _: 1
                                                        }))
                                                      : _createCommentVNode("", true)
                                                  ]),
                                                  _: 1
                                                })
                                              ]),
                                              _: 1
                                            }))
                                          : _createCommentVNode("", true),
                                        (!_ctx.chatStatus && (_ctx.userFullName || _ctx.username))
                                          ? (_openBlock(), _createBlock(_component_q_separator, { key: 1 }))
                                          : _createCommentVNode("", true),
                                        (_ctx.chatStatus)
                                          ? (_openBlock(), _createBlock(_component_m_user_status_menu, { key: 2 }))
                                          : _createCommentVNode("", true),
                                        (_ctx.chatStatus)
                                          ? (_openBlock(), _createBlock(_component_q_separator, { key: 3 }))
                                          : _createCommentVNode("", true),
                                        (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.accountMenuItems, (item) => {
                                          return _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                            key: item.url,
                                            clickable: "",
                                            onClick: $event => (_ctx.setUrl(item.url))
                                          }, {
                                            default: _withCtx(() => [
                                              _createVNode(_component_q_item_section, { avatar: "" }, {
                                                default: _withCtx(() => [
                                                  _createVNode(_component_m_menu_icon, {
                                                    name: item.icon || 'sym_o_chevron_right'
                                                  }, null, 8, ["name"])
                                                ]),
                                                _: 2
                                              }, 1024),
                                              _createVNode(_component_q_item_section, null, {
                                                default: _withCtx(() => [
                                                  _createTextVNode(_toDisplayString(item.label), 1)
                                                ]),
                                                _: 2
                                              }, 1024)
                                            ]),
                                            _: 2
                                          }, 1032, ["onClick"])), [
                                            [_directive_close_popup]
                                          ])
                                        }), 128)),
                                        (_ctx.accountMenuItems.length)
                                          ? (_openBlock(), _createBlock(_component_q_separator, { key: 4 }))
                                          : _createCommentVNode("", true),
                                        (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.accountPlugins, (accountPlugin, accountIndex) => {
                                          return (_openBlock(), _createBlock(_component_q_item, { key: accountIndex }, {
                                            default: _withCtx(() => [
                                              _createVNode(_component_q_item_section, null, {
                                                default: _withCtx(() => [
                                                  (_openBlock(), _createBlock(_resolveDynamicComponent(accountPlugin)))
                                                ]),
                                                _: 2
                                              }, 1024)
                                            ]),
                                            _: 2
                                          }, 1024))
                                        }), 128)),
                                        (_ctx.terminalUrl)
                                          ? _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                              key: 5,
                                              id: "m-account-terminal",
                                              clickable: "",
                                              onClick: $event => (_ctx.setUrl(_ctx.terminalUrl))
                                            }, {
                                              default: _withCtx(() => [
                                                _createVNode(_component_q_item_section, { avatar: "" }, {
                                                  default: _withCtx(() => [
                                                    _createVNode(_component_q_icon, { name: "terminal" })
                                                  ]),
                                                  _: 1
                                                }),
                                                _createVNode(_component_q_item_section, null, {
                                                  default: _withCtx(() => [
                                                    _createTextVNode(_toDisplayString(_ctx.labels.terminal), 1)
                                                  ]),
                                                  _: 1
                                                })
                                              ]),
                                              _: 1
                                            }, 8, ["onClick"])), [
                                              [_directive_close_popup]
                                            ])
                                          : _createCommentVNode("", true),
                                        (_ctx.pushOn)
                                          ? (_openBlock(), _createBlock(_component_m_push_item, { key: 6 }))
                                          : _createCommentVNode("", true),
                                        (_ctx.appearanceAllowed('QUASAR_DARK'))
                                          ? (_openBlock(), _createBlock(_component_q_item, {
                                              key: 7,
                                              tag: "label",
                                              clickable: ""
                                            }, {
                                              default: _withCtx(() => [
                                                _createVNode(_component_q_item_section, { avatar: "" }, {
                                                  default: _withCtx(() => [
                                                    _createVNode(_component_q_icon, { name: "dark_mode" })
                                                  ]),
                                                  _: 1
                                                }),
                                                _createVNode(_component_q_item_section, null, {
                                                  default: _withCtx(() => [
                                                    _createTextVNode(_toDisplayString(_ctx.labels.switchDarkLight), 1)
                                                  ]),
                                                  _: 1
                                                }),
                                                _createVNode(_component_q_item_section, { side: "" }, {
                                                  default: _withCtx(() => [
                                                    _createVNode(_component_q_toggle, {
                                                      dense: "",
                                                      "model-value": _ctx.$q.dark.isActive,
                                                      "onUpdate:modelValue": $event => (_ctx.switchDarkLight())
                                                    }, null, 8, ["model-value", "onUpdate:modelValue"])
                                                  ]),
                                                  _: 1
                                                })
                                              ]),
                                              _: 1
                                            }))
                                          : _createCommentVNode("", true),
                                        (_ctx.themeMenuAllowed())
                                          ? (_openBlock(), _createBlock(_component_q_item, {
                                              key: 8,
                                              id: "m-account-theme",
                                              clickable: ""
                                            }, {
                                              default: _withCtx(() => [
                                                _createVNode(_component_q_item_section, { avatar: "" }, {
                                                  default: _withCtx(() => [
                                                    _createVNode(_component_q_icon, { name: "style" })
                                                  ]),
                                                  _: 1
                                                }),
                                                _createVNode(_component_q_item_section, null, {
                                                  default: _withCtx(() => [
                                                    _createTextVNode(_toDisplayString(_ctx.labels.theme), 1)
                                                  ]),
                                                  _: 1
                                                }),
                                                _createVNode(_component_q_item_section, { side: "" }, {
                                                  default: _withCtx(() => [
                                                    _createVNode(_component_q_icon, { name: "chevron_right" })
                                                  ]),
                                                  _: 1
                                                }),
                                                _createVNode(_component_q_menu, {
                                                  anchor: "top end",
                                                  self: "top start",
                                                  id: "m-account-theme-menu"
                                                }, {
                                                  default: _withCtx(() => [
                                                    _createVNode(_component_q_list, {
                                                      dense: "",
                                                      style: {"min-width":"180px"}
                                                    }, {
                                                      default: _withCtx(() => [
                                                        (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.appearanceThemes(), (theme) => {
                                                          return _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                                            key: theme.id,
                                                            id: 'm-theme-' + theme.id,
                                                            clickable: "",
                                                            active: theme.id === _ctx.currentThemeId(),
                                                            onClick: $event => (_ctx.setScreenTheme(theme.id))
                                                          }, {
                                                            default: _withCtx(() => [
                                                              _createVNode(_component_q_item_section, { avatar: "" }, {
                                                                default: _withCtx(() => [
                                                                  _createVNode(_component_q_icon, {
                                                                    name: "check",
                                                                    class: _normalizeClass({invisible: theme.id !== _ctx.currentThemeId()})
                                                                  }, null, 8, ["class"])
                                                                ]),
                                                                _: 2
                                                              }, 1024),
                                                              _createVNode(_component_q_item_section, null, {
                                                                default: _withCtx(() => [
                                                                  _createTextVNode(_toDisplayString(theme.description), 1)
                                                                ]),
                                                                _: 2
                                                              }, 1024)
                                                            ]),
                                                            _: 2
                                                          }, 1032, ["id", "active", "onClick"])), [
                                                            [_directive_close_popup, 2]
                                                          ])
                                                        }), 128))
                                                      ]),
                                                      _: 1
                                                    })
                                                  ]),
                                                  _: 1
                                                })
                                              ]),
                                              _: 1
                                            }))
                                          : _createCommentVNode("", true),
                                        (_ctx.appearanceMenuAllowed())
                                          ? _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                              key: 9,
                                              id: "m-account-appearance",
                                              clickable: "",
                                              onClick: $event => (_ctx.appearanceShow = true)
                                            }, {
                                              default: _withCtx(() => [
                                                _createVNode(_component_q_item_section, { avatar: "" }, {
                                                  default: _withCtx(() => [
                                                    _createVNode(_component_q_icon, { name: "palette" })
                                                  ]),
                                                  _: 1
                                                }),
                                                _createVNode(_component_q_item_section, null, {
                                                  default: _withCtx(() => [
                                                    _createTextVNode(_toDisplayString(_ctx.labels.appearance) + "…", 1)
                                                  ]),
                                                  _: 1
                                                })
                                              ]),
                                              _: 1
                                            }, 8, ["onClick"])), [
                                              [_directive_close_popup]
                                            ])
                                          : _createCommentVNode("", true),
                                        _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                          clickable: "",
                                          onClick: _ctx.reLoginShowDialog
                                        }, {
                                          default: _withCtx(() => [
                                            _createVNode(_component_q_item_section, { avatar: "" }, {
                                              default: _withCtx(() => [
                                                _createVNode(_component_q_icon, { name: "autorenew" })
                                              ]),
                                              _: 1
                                            }),
                                            _createVNode(_component_q_item_section, null, {
                                              default: _withCtx(() => [
                                                _createTextVNode(_toDisplayString(_ctx.labels.reLogin), 1)
                                              ]),
                                              _: 1
                                            })
                                          ]),
                                          _: 1
                                        }, 8, ["onClick"])), [
                                          [_directive_close_popup]
                                        ]),
                                        _createVNode(_component_q_separator),
                                        _createVNode(_component_q_item, {
                                          clickable: "",
                                          tag: "a",
                                          href: _ctx.shell.logoutUrl,
                                          "data-confirm": _ctx.labels.logout + ' ' + _ctx.userFullName + '?',
                                          onClick: _ctx.logoutClick
                                        }, {
                                          default: _withCtx(() => [
                                            _createVNode(_component_q_item_section, { avatar: "" }, {
                                              default: _withCtx(() => [
                                                _createVNode(_component_q_icon, {
                                                  name: "logout",
                                                  color: "negative"
                                                })
                                              ]),
                                              _: 1
                                            }),
                                            _createVNode(_component_q_item_section, { class: "text-negative" }, {
                                              default: _withCtx(() => [
                                                _createTextVNode(_toDisplayString(_ctx.labels.logout), 1)
                                              ]),
                                              _: 1
                                            })
                                          ]),
                                          _: 1
                                        }, 8, ["href", "data-confirm", "onClick"])
                                      ]),
                                      _: 1
                                    })
                                  ]),
                                  _: 1
                                })
                              ]),
                              _: 1
                            }, 8, ["aria-label"]),
                            (_ctx.terminalOn && !_ctx.handheld)
                              ? (_openBlock(), _createBlock(_component_m_terminal_button, { key: 7 }))
                              : _createCommentVNode("", true),
                            (_ctx.assistOn && !_ctx.handheld)
                              ? (_openBlock(), _createBlock(_component_m_assist_button, { key: 8 }))
                              : _createCommentVNode("", true)
                          ]),
                          _: 1
                        })
                      ]),
                      _: 1
                    }),
                    (!_ctx.handheld)
                      ? (_openBlock(), _createBlock(_component_q_drawer, {
                          key: 0,
                          modelValue: _ctx.leftOpen,
                          "onUpdate:modelValue": $event => ((_ctx.leftOpen) = $event),
                          side: "left",
                          bordered: "",
                          width: _ctx.leftWidthShown,
                          mini: _ctx.leftMiniShown,
                          "mini-width": 56,
                          breakpoint: 1023
                        }, {
                          default: _withCtx(() => [
                            (_ctx.$q.screen.width > 1023)
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 0,
                                  class: _normalizeClass(["m-drawer-resize", {'m-drawer-resize-active': _ctx.leftResizing}]),
                                  role: "separator",
                                  "aria-orientation": "vertical",
                                  tabindex: "0",
                                  "aria-label": _ctx.labels.resizeMenu,
                                  "aria-valuenow": _ctx.leftMiniShown ? 56 : _ctx.leftWidthShown,
                                  "aria-valuemin": "56",
                                  "aria-valuemax": _ctx.leftWidthMax,
                                  title: _ctx.labels.resizeMenu,
                                  onPointerdown: _ctx.leftResizeStart,
                                  onKeydown: _ctx.leftResizeKey,
                                  onDblclick: _ctx.toggleLeftMini
                                }, null, 42, ["aria-label", "aria-valuenow", "aria-valuemax", "title", "onPointerdown", "onKeydown", "onDblclick"]))
                              : _createCommentVNode("", true),
                            _createElementVNode("div", { class: "column fit no-wrap" }, [
                              _createVNode(_component_q_scroll_area, { class: "col" }, {
                                default: _withCtx(() => [
                                  _createVNode(_component_m_menu_drawer, { mini: _ctx.leftMiniShown }, null, 8, ["mini"])
                                ]),
                                _: 1
                              }),
                              (_ctx.$q.screen.width > 1023)
                                ? (_openBlock(), _createElementBlock("div", {
                                    key: 0,
                                    class: _normalizeClass(["m-drawer-foot", _ctx.leftMini ? 'flex-center' : 'justify-end'])
                                  }, [
                                    _createVNode(_component_q_btn, {
                                      flat: "",
                                      round: "",
                                      dense: "",
                                      size: "sm",
                                      color: "grey-7",
                                      icon: _ctx.leftMini ? 'chevron_right' : 'chevron_left',
                                      "aria-label": _ctx.leftMini ? _ctx.labels.expandMenu : _ctx.labels.collapseMenu,
                                      onClick: _ctx.toggleLeftMini
                                    }, {
                                      default: _withCtx(() => [
                                        _createVNode(_component_q_tooltip, null, {
                                          default: _withCtx(() => [
                                            _createTextVNode(_toDisplayString(_ctx.leftMini ? _ctx.labels.expandMenu : _ctx.labels.collapseMenu), 1)
                                          ]),
                                          _: 1
                                        })
                                      ]),
                                      _: 1
                                    }, 8, ["icon", "aria-label", "onClick"])
                                  ], 2))
                                : _createCommentVNode("", true)
                            ])
                          ]),
                          _: 1
                        }, 8, ["modelValue", "onUpdate:modelValue", "width", "mini"]))
                      : _createCommentVNode("", true),
                    (_ctx.assistOn)
                      ? (_openBlock(), _createBlock(_component_m_shell_assist, { key: 1 }))
                      : _createCommentVNode("", true),
                    _createVNode(_component_q_page_container, { id: "m-canvas" }, {
                      default: _withCtx(() => [
                        _withDirectives(_createVNode(_component_q_page, { class: "q-pa-sm" }, {
                          default: _withCtx(() => [
                            _createVNode(_component_m_subscreens_active)
                          ]),
                          _: 1
                        }, 512), [
                          [_vShow, !_ctx.assistCanvasShown]
                        ]),
                        (_ctx.assistOn)
                          ? (_openBlock(), _createBlock(_component_m_assist_canvas, { key: 0 }))
                          : _createCommentVNode("", true),
                        (_ctx.trayTabs.length)
                          ? (_openBlock(), _createBlock(_component_m_shell_tray, { key: 1 }))
                          : _createCommentVNode("", true),
                        (_ctx.callsOn)
                          ? (_openBlock(), _createBlock(_component_m_call_dock, { key: 2 }))
                          : _createCommentVNode("", true)
                      ]),
                      _: 1
                    }),
                    (!_ctx.handheld)
                      ? (_openBlock(), _createBlock(_component_q_footer, {
                          key: 2,
                          bordered: "",
                          id: "footer",
                          class: _normalizeClass(["text-caption q-pa-xs", _ctx.$q.dark.isActive ? 'bg-dark text-grey-5' : 'bg-grey-2 text-grey-8'])
                        }, {
                          default: _withCtx(() => [
                            _createElementVNode("div", {
                              innerHTML: _ctx.shell.footerHtml,
                              class: "row full-width"
                            }, null, 8, ["innerHTML"])
                          ]),
                          _: 1
                        }, 8, ["class"]))
                      : _createCommentVNode("", true)
                  ]),
                  _: 1
                }),
                (_ctx.floatsOn)
                  ? (_openBlock(), _createBlock(_component_m_float_layer, { key: 0 }))
                  : _createCommentVNode("", true),
                (_ctx.floatsOn)
                  ? (_openBlock(), _createBlock(_component_m_float_screens, { key: 1 }))
                  : _createCommentVNode("", true),
                (_ctx.terminalOn)
                  ? (_openBlock(), _createBlock(_component_m_terminal_copy, { key: 2 }))
                  : _createCommentVNode("", true),
                (_ctx.terminalOn && _ctx.floatsOn)
                  ? (_openBlock(), _createBlock(_component_m_terminal_floats, { key: 3 }))
                  : _createCommentVNode("", true),
                _createVNode(_component_m_dialog, {
                  modelValue: _ctx.reLoginShow,
                  "onUpdate:modelValue": $event => ((_ctx.reLoginShow) = $event),
                  width: "400",
                  title: _ctx.labels.reLogin
                }, {
                  default: _withCtx(() => [
                    (_ctx.reLoginMfaData)
                      ? (_openBlock(), _createElementBlock("div", { key: 0 }, [
                          _createElementVNode("div", { class: "text-center q-pb-sm" }, [
                            _createTextVNode("User "),
                            _createElementVNode("strong", null, _toDisplayString(_ctx.username), 1),
                            _createTextVNode(" requires an authentication code, you have these options:")
                          ]),
                          _createElementVNode("div", { class: "text-center q-pb-sm" }, _toDisplayString(_ctx.reLoginMfaData.factorTypeDescriptions.join(", ")), 1),
                          _createVNode(_component_q_form, {
                            onSubmit: _withModifiers(_ctx.reLoginVerifyOtp, ["prevent"]),
                            autocapitalize: "off",
                            autocomplete: "off",
                            class: "q-gutter-y-sm"
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_m_text_line, {
                                modelValue: _ctx.reLoginOtp,
                                "onUpdate:modelValue": $event => ((_ctx.reLoginOtp) = $event),
                                name: "code",
                                type: "password",
                                label: _ctx.labels.authenticationCode
                              }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                              _createVNode(_component_q_btn, {
                                unelevated: "",
                                "no-caps": "",
                                color: "primary",
                                type: "submit",
                                label: _ctx.labels.signIn
                              }, null, 8, ["label"])
                            ]),
                            _: 1
                          }, 8, ["onSubmit"]),
                          (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.reLoginMfaData.sendableFactors, (sendableFactor) => {
                            return (_openBlock(), _createElementBlock("div", {
                              key: sendableFactor.factorId,
                              class: "q-pt-sm"
                            }, [
                              _createVNode(_component_q_btn, {
                                unelevated: "",
                                "no-caps": "",
                                dense: "",
                                class: "m-btn-tonal",
                                label: _ctx.labels.sendCodeTo + ' ' + sendableFactor.factorOption,
                                onClick: _withModifiers($event => (_ctx.reLoginSendOtp(sendableFactor.factorId)), ["prevent"])
                              }, null, 8, ["label", "onClick"])
                            ]))
                          }), 128))
                        ]))
                      : (_openBlock(), _createElementBlock("div", { key: 1 }, [
                          _createElementVNode("div", { class: "text-center q-pb-sm" }, [
                            _createTextVNode(_toDisplayString(_ctx.t('Please sign in to continue as user')) + " ", 1),
                            _createElementVNode("strong", null, _toDisplayString(_ctx.username), 1)
                          ]),
                          _createVNode(_component_q_form, {
                            onSubmit: _withModifiers(_ctx.reLoginSubmit, ["prevent"]),
                            autocapitalize: "off",
                            autocomplete: "off",
                            class: "q-gutter-y-sm"
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_m_text_line, {
                                modelValue: _ctx.reLoginPassword,
                                "onUpdate:modelValue": $event => ((_ctx.reLoginPassword) = $event),
                                name: "password",
                                type: "password",
                                label: _ctx.labels.password
                              }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                              _createElementVNode("div", null, [
                                _createVNode(_component_q_btn, {
                                  unelevated: "",
                                  "no-caps": "",
                                  color: "primary",
                                  type: "submit",
                                  label: _ctx.labels.signIn
                                }, null, 8, ["label"]),
                                _createVNode(_component_q_btn, {
                                  flat: "",
                                  "no-caps": "",
                                  color: "negative",
                                  onClick: _withModifiers(_ctx.reLoginReload, ["prevent"]),
                                  label: _ctx.labels.reloadPage
                                }, null, 8, ["onClick", "label"])
                              ])
                            ]),
                            _: 1
                          }, 8, ["onSubmit"])
                        ]))
                  ]),
                  _: 1
                }, 8, ["modelValue", "onUpdate:modelValue", "title"]),
                _createVNode(_component_m_shell_palette),
                _createVNode(_component_m_shell_quick_create),
                _createVNode(_component_m_shell_keys),
                _createVNode(_component_m_appearance_dialog),
                (_ctx.chatStatus)
                  ? (_openBlock(), _createBlock(_component_m_user_status_dialog, { key: 4 }))
                  : _createCommentVNode("", true)
              ], 64))
            }
        } },
        "m-radio": { hash: "a9ce2610", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, createVNode: _createVNode, mergeProps: _mergeProps } = Vue

            return function render(_ctx, _cache) {
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_option_group = _resolveComponent("q-option-group")
              const _component_m_field = _resolveComponent("m-field")

              return (_openBlock(), _createBlock(_component_m_field, _mergeProps({
                borderless: "",
                class: "m-field-group",
                label: _ctx.label,
                "bg-color": _ctx.bg,
                disable: _ctx.disable
              }, _ctx.errorAttrs), {
                default: _withCtx(() => [
                  (_ctx.tooltip)
                    ? (_openBlock(), _createBlock(_component_q_tooltip, { key: 0 }, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.tooltip), 1)
                        ]),
                        _: 1
                      }))
                    : _createCommentVNode("", true),
                  _createVNode(_component_q_option_group, {
                    type: "radio",
                    inline: "",
                    dense: "",
                    size: "sm",
                    options: _ctx.options,
                    "model-value": _ctx.local,
                    "onUpdate:modelValue": _ctx.onInput,
                    name: _ctx.name,
                    id: _ctx.id,
                    disable: _ctx.disable
                  }, null, 8, ["options", "model-value", "onUpdate:modelValue", "name", "id", "disable"])
                ]),
                _: 1
              }, 16, ["label", "bg-color", "disable"]))
            }
        } },
        "m-range-find": { hash: "c79ddf98", make: function (Vue) {
            const { resolveComponent: _resolveComponent, createVNode: _createVNode, openBlock: _openBlock, createElementBlock: _createElementBlock } = Vue

            return function render(_ctx, _cache) {
              const _component_m_text_line = _resolveComponent("m-text-line")

              return (_openBlock(), _createElementBlock("div", { class: "row" }, [
                _createVNode(_component_m_text_line, {
                  label: _ctx.label + ' From',
                  name: _ctx.name + '_from',
                  id: _ctx.id + '_from',
                  size: _ctx.size,
                  maxlength: _ctx.maxlength,
                  form: _ctx.form,
                  tooltip: _ctx.tooltip,
                  modelValue: _ctx.fields[_ctx.name + '_from'],
                  "onUpdate:modelValue": $event => ((_ctx.fields[_ctx.name + '_from']) = $event)
                }, null, 8, ["label", "name", "id", "size", "maxlength", "form", "tooltip", "modelValue", "onUpdate:modelValue"]),
                _createVNode(_component_m_text_line, {
                  class: "q-pl-xs",
                  label: _ctx.label + ' Thru',
                  name: _ctx.name + '_thru',
                  id: _ctx.id + '_thru',
                  size: _ctx.size,
                  maxlength: _ctx.maxlength,
                  form: _ctx.form,
                  tooltip: _ctx.tooltip,
                  modelValue: _ctx.fields[_ctx.name + '_thru'],
                  "onUpdate:modelValue": $event => ((_ctx.fields[_ctx.name + '_thru']) = $event)
                }, null, 8, ["label", "name", "id", "size", "maxlength", "form", "tooltip", "modelValue", "onUpdate:modelValue"])
              ]))
            }
        } },
        "m-record-boards": { hash: "354cbfda", make: function (Vue) {
            const { renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, resolveComponent: _resolveComponent, createBlock: _createBlock, createCommentVNode: _createCommentVNode } = Vue

            return function render(_ctx, _cache) {
              const _component_q_btn = _resolveComponent("q-btn")

              return (_ctx.boards.length)
                ? (_openBlock(), _createElementBlock("div", {
                    key: 0,
                    class: "row items-center q-gutter-xs m-record-boards"
                  }, [
                    (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.boards, (b) => {
                      return (_openBlock(), _createBlock(_component_q_btn, {
                        key: b.wikiPageId,
                        flat: "",
                        dense: "",
                        icon: "sym_o_draw",
                        label: b.title,
                        onClick: $event => (_ctx.open(b.wikiPageId))
                      }, null, 8, ["label", "onClick"]))
                    }), 128))
                  ]))
                : _createCommentVNode("", true)
            }
        } },
        "m-record-card": { hash: "a6c7966d", make: function (Vue) {
            const { resolveComponent: _resolveComponent, createVNode: _createVNode, withCtx: _withCtx, toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, createElementBlock: _createElementBlock, renderList: _renderList, Fragment: _Fragment, createElementVNode: _createElementVNode, normalizeClass: _normalizeClass } = Vue

            return function render(_ctx, _cache) {
              const _component_m_menu_icon = _resolveComponent("m-menu-icon")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_m_link = _resolveComponent("m-link")
              const _component_q_item_label = _resolveComponent("q-item-label")
              const _component_q_chip = _resolveComponent("q-chip")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_skeleton = _resolveComponent("q-skeleton")
              const _component_q_card = _resolveComponent("q-card")

              return (_openBlock(), _createBlock(_component_q_card, {
                flat: "",
                bordered: "",
                class: "m-record-card"
              }, {
                default: _withCtx(() => [
                  (_ctx.info)
                    ? (_openBlock(), _createBlock(_component_q_item, {
                        key: 0,
                        dense: _ctx.dense,
                        class: "m-record-card-item"
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_item_section, {
                            avatar: "",
                            class: "m-record-card-icon"
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_m_menu_icon, {
                                name: _ctx.info.icon,
                                size: "sm"
                              }, null, 8, ["name"])
                            ]),
                            _: 1
                          }),
                          _createVNode(_component_q_item_section, { class: "m-record-card-body" }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_item_label, { class: "ellipsis text-weight-medium" }, {
                                default: _withCtx(() => [
                                  (_ctx.info.url)
                                    ? (_openBlock(), _createBlock(_component_m_link, {
                                        key: 0,
                                        href: _ctx.info.url,
                                        class: "m-link-text"
                                      }, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(_ctx.info.title), 1)
                                        ]),
                                        _: 1
                                      }, 8, ["href"]))
                                    : (_openBlock(), _createElementBlock("span", { key: 1 }, _toDisplayString(_ctx.info.title), 1))
                                ]),
                                _: 1
                              }),
                              _createVNode(_component_q_item_label, {
                                caption: "",
                                class: "ellipsis"
                              }, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.info.typeLabel), 1),
                                  (_ctx.info.typeLabel && _ctx.info.id)
                                    ? (_openBlock(), _createElementBlock("span", { key: 0 }, " · "))
                                    : _createCommentVNode("", true),
                                  _createTextVNode(_toDisplayString(_ctx.info.id), 1)
                                ]),
                                _: 1
                              }),
                              (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.info.fields, (field) => {
                                return (_openBlock(), _createBlock(_component_q_item_label, {
                                  key: field.label,
                                  caption: "",
                                  class: "ellipsis"
                                }, {
                                  default: _withCtx(() => [
                                    _createElementVNode("span", { class: "m-muted" }, _toDisplayString(field.label), 1),
                                    _createTextVNode(" " + _toDisplayString(field.value), 1)
                                  ]),
                                  _: 2
                                }, 1024))
                              }), 128))
                            ]),
                            _: 1
                          }),
                          (_ctx.info.status)
                            ? (_openBlock(), _createBlock(_component_q_item_section, {
                                key: 0,
                                side: "",
                                top: ""
                              }, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_chip, {
                                    dense: "",
                                    square: "",
                                    class: _normalizeClass('m-tonal text-' + _ctx.info.status.color)
                                  }, {
                                    default: _withCtx(() => [
                                      _createTextVNode(_toDisplayString(_ctx.info.status.label), 1)
                                    ]),
                                    _: 1
                                  }, 8, ["class"])
                                ]),
                                _: 1
                              }))
                            : _createCommentVNode("", true)
                        ]),
                        _: 1
                      }, 8, ["dense"]))
                    : (_ctx.failed || !_ctx.requestKey)
                      ? (_openBlock(), _createBlock(_component_q_item, {
                          key: 1,
                          dense: _ctx.dense,
                          class: "m-record-card-item"
                        }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_item_section, { class: "m-muted" }, {
                              default: _withCtx(() => [
                                _createTextVNode(_toDisplayString(_ctx.recordEntity) + " " + _toDisplayString(_ctx.recordId), 1)
                              ]),
                              _: 1
                            })
                          ]),
                          _: 1
                        }, 8, ["dense"]))
                      : (_openBlock(), _createBlock(_component_q_item, {
                          key: 2,
                          dense: _ctx.dense,
                          class: "m-record-card-item"
                        }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_item_section, { avatar: "" }, {
                              default: _withCtx(() => [
                                _createVNode(_component_q_skeleton, {
                                  type: "QAvatar",
                                  size: "24px"
                                })
                              ]),
                              _: 1
                            }),
                            _createVNode(_component_q_item_section, null, {
                              default: _withCtx(() => [
                                _createVNode(_component_q_skeleton, {
                                  type: "text",
                                  width: "60%"
                                }),
                                _createVNode(_component_q_skeleton, {
                                  type: "text",
                                  width: "40%"
                                })
                              ]),
                              _: 1
                            })
                          ]),
                          _: 1
                        }, 8, ["dense"]))
                ]),
                _: 1
              }))
            }
        } },
        "m-record-files": { hash: "948d567c", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, createVNode: _createVNode, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, normalizeClass: _normalizeClass } = Vue

            return function render(_ctx, _cache) {
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_m_dynamic_container = _resolveComponent("m-dynamic-container")

              return (_ctx.loadUrl)
                ? (_openBlock(), _createElementBlock("div", {
                    key: 0,
                    class: _normalizeClass('m-record-panel m-record-panel-' + _ctx.kind)
                  }, [
                    (_ctx.canFloat)
                      ? (_openBlock(), _createElementBlock("div", {
                          key: 0,
                          class: "row justify-end"
                        }, [
                          _createVNode(_component_q_btn, {
                            flat: "",
                            dense: "",
                            round: "",
                            size: "sm",
                            icon: "sym_o_open_in_new",
                            class: "m-record-panel-float",
                            "aria-label": _ctx.$root.labels.openInWindow,
                            onClick: _ctx.float
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_tooltip, null, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.$root.labels.openInWindow), 1)
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["aria-label", "onClick"])
                        ]))
                      : _createCommentVNode("", true),
                    _createVNode(_component_m_dynamic_container, {
                      ref: "container",
                      id: _ctx.containerId,
                      url: _ctx.loadUrl
                    }, null, 8, ["id", "url"])
                  ], 2))
                : _createCommentVNode("", true)
            }
        } },
        "m-rich-text": { hash: "408a3559", make: function (Vue) {
            const { resolveComponent: _resolveComponent, createVNode: _createVNode, createElementVNode: _createElementVNode, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, toDisplayString: _toDisplayString, renderList: _renderList, Fragment: _Fragment, createBlock: _createBlock, createTextVNode: _createTextVNode, withCtx: _withCtx, resolveDirective: _resolveDirective, withDirectives: _withDirectives, withModifiers: _withModifiers, normalizeClass: _normalizeClass, withKeys: _withKeys, normalizeStyle: _normalizeStyle, vShow: _vShow, Teleport: _Teleport } = Vue

            return function render(_ctx, _cache) {
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_m_text_area = _resolveComponent("m-text-area")
              const _component_q_separator = _resolveComponent("q-separator")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_btn_dropdown = _resolveComponent("q-btn-dropdown")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_input = _resolveComponent("q-input")
              const _component_q_spinner_dots = _resolveComponent("q-spinner-dots")
              const _component_q_space = _resolveComponent("q-space")
              const _component_q_select = _resolveComponent("q-select")
              const _component_m_avatar = _resolveComponent("m-avatar")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_openBlock(), _createElementBlock("div", {
                class: _normalizeClass(["m-rich-text", {'m-rich-text-light': _ctx.light, 'm-rich-text-focused': _ctx.focused}]),
                "data-state": _ctx.state
              }, [
                (_ctx.state === 'failed' && !_ctx.collab)
                  ? (_openBlock(), _createElementBlock("div", { key: 0 }, [
                      _createElementVNode("div", { class: "row items-center q-mb-xs" }, [
                        _createVNode(_component_q_btn, {
                          dense: "",
                          flat: "",
                          "no-caps": "",
                          icon: "sym_o_refresh",
                          label: _ctx.t('Try the editor again'),
                          onClick: _ctx.retryEditor
                        }, null, 8, ["label", "onClick"])
                      ]),
                      _createVNode(_component_m_text_area, {
                        "editor-type": "html",
                        "model-value": _ctx.local,
                        "onUpdate:modelValue": _ctx.onInput,
                        name: _ctx.name,
                        id: _ctx.id,
                        label: _ctx.label,
                        form: _ctx.form,
                        disable: _ctx.disable,
                        readonly: _ctx.readonly,
                        tooltip: _ctx.tooltip
                      }, null, 8, ["model-value", "onUpdate:modelValue", "name", "id", "label", "form", "disable", "readonly", "tooltip"])
                    ]))
                  : (_openBlock(), _createElementBlock(_Fragment, { key: 1 }, [
                      (_ctx.label)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 0,
                            class: "text-caption m-muted m-rich-text-label"
                          }, _toDisplayString(_ctx.label), 1))
                        : _createCommentVNode("", true),
                      _createElementVNode("div", {
                        class: _normalizeClass(["m-rich-text-box", [_ctx.bg ? 'bg-' + _ctx.bg : '', _ctx.errorAttrs.error ? 'm-rich-text-error' : '']])
                      }, [
                        (!_ctx.readonly)
                          ? (_openBlock(), _createElementBlock("div", {
                              key: 0,
                              class: "m-rich-text-toolbar row items-center"
                            }, [
                              (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.buttons, (button) => {
                                return (_openBlock(), _createElementBlock(_Fragment, {
                                  key: button.key
                                }, [
                                  (button.separator)
                                    ? (_openBlock(), _createBlock(_component_q_separator, {
                                        key: 0,
                                        vertical: "",
                                        class: "q-mx-xs"
                                      }))
                                    : (button.key === 'block')
                                      ? (_openBlock(), _createBlock(_component_q_btn_dropdown, {
                                          key: 1,
                                          flat: "",
                                          dense: "",
                                          "no-caps": "",
                                          size: "sm",
                                          label: _ctx.t(_ctx.blockLabel),
                                          disable: !_ctx.editable || _ctx.isPlain,
                                          class: "m-rich-text-block",
                                          "content-class": "m-rich-text-menu"
                                        }, {
                                          default: _withCtx(() => [
                                            _createVNode(_component_q_list, { dense: "" }, {
                                              default: _withCtx(() => [
                                                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.blocks, (block) => {
                                                  return _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                                    key: block.key,
                                                    clickable: "",
                                                    onClick: $event => (_ctx.run(block.key)),
                                                    active: _ctx.blockLabel === block.label
                                                  }, {
                                                    default: _withCtx(() => [
                                                      _createVNode(_component_q_item_section, null, {
                                                        default: _withCtx(() => [
                                                          _createTextVNode(_toDisplayString(_ctx.t(block.label)), 1)
                                                        ]),
                                                        _: 2
                                                      }, 1024)
                                                    ]),
                                                    _: 2
                                                  }, 1032, ["onClick", "active"])), [
                                                    [_directive_close_popup]
                                                  ])
                                                }), 128))
                                              ]),
                                              _: 1
                                            })
                                          ]),
                                          _: 1
                                        }, 8, ["label", "disable"]))
                                      : (button.key === 'table')
                                        ? (_openBlock(), _createBlock(_component_q_btn_dropdown, {
                                            key: 2,
                                            flat: "",
                                            dense: "",
                                            size: "sm",
                                            icon: "sym_o_table",
                                            disable: !_ctx.editable || _ctx.isPlain,
                                            class: "m-rich-text-table",
                                            "content-class": "m-rich-text-menu",
                                            "aria-label": _ctx.t('Table'),
                                            onMousedown: _withModifiers(() => {}, ["prevent"])
                                          }, {
                                            default: _withCtx(() => [
                                              _createVNode(_component_q_list, { dense: "" }, {
                                                default: _withCtx(() => [
                                                  (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.tableItems, (item) => {
                                                    return _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                                      key: item.key,
                                                      clickable: "",
                                                      onClick: $event => (_ctx.run(item.key))
                                                    }, {
                                                      default: _withCtx(() => [
                                                        _createVNode(_component_q_item_section, null, {
                                                          default: _withCtx(() => [
                                                            _createTextVNode(_toDisplayString(_ctx.t(item.label)), 1)
                                                          ]),
                                                          _: 2
                                                        }, 1024)
                                                      ]),
                                                      _: 2
                                                    }, 1032, ["onClick"])), [
                                                      [_directive_close_popup]
                                                    ])
                                                  }), 128))
                                                ]),
                                                _: 1
                                              })
                                            ]),
                                            _: 1
                                          }, 8, ["disable", "aria-label", "onMousedown"]))
                                        : (_openBlock(), _createBlock(_component_q_btn, {
                                            key: 3,
                                            flat: "",
                                            dense: "",
                                            size: "sm",
                                            icon: button.icon,
                                            "data-command": button.key,
                                            "aria-label": _ctx.t(button.label),
                                            color: (button.key === 'plain' ? _ctx.isPlain : _ctx.active[button.key]) ? 'primary' : undefined,
                                            class: _normalizeClass({'m-rich-text-on': button.key === 'plain' ? _ctx.isPlain : _ctx.active[button.key]}),
                                            disable: button.key === 'plain' ? (_ctx.disable || _ctx.state !== 'ready') : (!_ctx.editable || _ctx.isPlain),
                                            onMousedown: _withModifiers(() => {}, ["prevent"]),
                                            onClick: $event => (_ctx.run(button.key))
                                          }, {
                                            default: _withCtx(() => [
                                              _createVNode(_component_q_tooltip, null, {
                                                default: _withCtx(() => [
                                                  _createTextVNode(_toDisplayString(_ctx.t(button.label)), 1)
                                                ]),
                                                _: 2
                                              }, 1024)
                                            ]),
                                            _: 2
                                          }, 1032, ["icon", "data-command", "aria-label", "color", "class", "disable", "onMousedown", "onClick"]))
                                ], 64))
                              }), 128)),
                              (_ctx.textActions.length)
                                ? (_openBlock(), _createBlock(_component_q_btn_dropdown, {
                                    key: 0,
                                    flat: "",
                                    dense: "",
                                    size: "sm",
                                    icon: "sym_o_auto_awesome",
                                    disable: !_ctx.canEdit || (_ctx.state !== 'ready' && !_ctx.isPlain),
                                    class: "m-rich-text-assist",
                                    "content-class": "m-rich-text-menu",
                                    "data-assist-text-actions": "",
                                    "aria-label": _ctx.assistLabel,
                                    onMousedown: _withModifiers(() => {}, ["prevent"])
                                  }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_list, { dense: "" }, {
                                        default: _withCtx(() => [
                                          (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.textActions, (item) => {
                                            return _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                              key: item.key,
                                              clickable: "",
                                              "data-assist-text-action": item.key,
                                              onClick: $event => (_ctx.textAction(item))
                                            }, {
                                              default: _withCtx(() => [
                                                _createVNode(_component_q_item_section, null, {
                                                  default: _withCtx(() => [
                                                    _createTextVNode(_toDisplayString(item.label), 1)
                                                  ]),
                                                  _: 2
                                                }, 1024)
                                              ]),
                                              _: 2
                                            }, 1032, ["data-assist-text-action", "onClick"])), [
                                              [_directive_close_popup]
                                            ])
                                          }), 128))
                                        ]),
                                        _: 1
                                      })
                                    ]),
                                    _: 1
                                  }, 8, ["disable", "aria-label", "onMousedown"]))
                                : _createCommentVNode("", true)
                            ]))
                          : _createCommentVNode("", true),
                        _createElementVNode("input", {
                          ref: "imageFile",
                          type: "file",
                          accept: "image/png,image/gif,image/jpeg,image/webp",
                          style: {"display":"none"},
                          onChange: _ctx.onImageFile
                        }, null, 40, ["onChange"]),
                        (_ctx.asking)
                          ? (_openBlock(), _createElementBlock("div", {
                              key: 1,
                              class: "m-rich-text-ask row items-center no-wrap q-px-sm q-py-xs q-gutter-x-xs"
                            }, [
                              _createVNode(_component_q_input, {
                                ref: "askInput",
                                dense: "",
                                outlined: "",
                                "hide-bottom-space": "",
                                class: "col",
                                modelValue: _ctx.askValue,
                                "onUpdate:modelValue": $event => ((_ctx.askValue) = $event),
                                placeholder: _ctx.asking === 'image' ? 'https://…/picture.png' : 'https://…',
                                "aria-label": _ctx.t(_ctx.asking === 'image' ? 'Image address' : 'Link address'),
                                onKeydown: [
                                  _withKeys(_withModifiers(_ctx.applyAsk, ["prevent"]), ["enter"]),
                                  _withKeys(_withModifiers($event => (_ctx.asking = null), ["prevent","stop"]), ["esc"])
                                ]
                              }, null, 8, ["modelValue", "onUpdate:modelValue", "placeholder", "aria-label", "onKeydown"]),
                              (_ctx.asking === 'image')
                                ? (_openBlock(), _createBlock(_component_q_btn, {
                                    key: 0,
                                    dense: "",
                                    flat: "",
                                    "no-caps": "",
                                    icon: "sym_o_upload",
                                    label: _ctx.t('File'),
                                    onClick: _ctx.pickImage
                                  }, null, 8, ["label", "onClick"]))
                                : _createCommentVNode("", true),
                              _createVNode(_component_q_btn, {
                                dense: "",
                                unelevated: "",
                                "no-caps": "",
                                class: "m-btn-tonal",
                                label: _ctx.t('Apply'),
                                onClick: _ctx.applyAsk
                              }, null, 8, ["label", "onClick"]),
                              (_ctx.asking === 'link' && _ctx.active.link)
                                ? (_openBlock(), _createBlock(_component_q_btn, {
                                    key: 1,
                                    dense: "",
                                    flat: "",
                                    "no-caps": "",
                                    label: _ctx.t('Remove'),
                                    onClick: _ctx.removeLink
                                  }, null, 8, ["label", "onClick"]))
                                : _createCommentVNode("", true),
                              _createVNode(_component_q_btn, {
                                dense: "",
                                flat: "",
                                round: "",
                                size: "sm",
                                icon: "sym_o_close",
                                "aria-label": _ctx.t('Close'),
                                onClick: $event => (_ctx.asking = null)
                              }, null, 8, ["aria-label", "onClick"])
                            ]))
                          : _createCommentVNode("", true),
                        (_ctx.proposal)
                          ? (_openBlock(), _createElementBlock("div", {
                              key: 2,
                              class: "m-rich-text-proposal q-px-sm q-py-xs",
                              "data-assist-text-proposal": "",
                              "data-state": _ctx.proposal.state,
                              "data-action": _ctx.proposal.key
                            }, [
                              (_ctx.proposal.state === 'loading')
                                ? (_openBlock(), _createElementBlock("div", {
                                    key: 0,
                                    class: "row items-center text-caption m-muted"
                                  }, [
                                    _createVNode(_component_q_spinner_dots, {
                                      size: "16px",
                                      class: "q-mr-xs"
                                    }),
                                    _createTextVNode(_toDisplayString(_ctx.proposal.label), 1)
                                  ]))
                                : (_ctx.proposal.state === 'failed')
                                  ? (_openBlock(), _createElementBlock("div", {
                                      key: 1,
                                      class: "text-caption text-negative"
                                    }, _toDisplayString(_ctx.proposal.error), 1))
                                  : (_openBlock(), _createElementBlock("div", {
                                      key: 2,
                                      class: "m-rich-text-proposal-text"
                                    }, _toDisplayString(_ctx.proposal.text), 1)),
                              _createElementVNode("div", { class: "row q-gutter-x-xs q-mt-xs" }, [
                                (_ctx.proposal.state === 'ready')
                                  ? (_openBlock(), _createElementBlock(_Fragment, { key: 0 }, [
                                      _createVNode(_component_q_btn, {
                                        dense: "",
                                        unelevated: "",
                                        "no-caps": "",
                                        color: "primary",
                                        label: _ctx.proposal.labels.replace,
                                        "data-assist-text-apply": "replace",
                                        onClick: $event => (_ctx.useProposal('replace'))
                                      }, null, 8, ["label", "onClick"]),
                                      _createVNode(_component_q_btn, {
                                        dense: "",
                                        flat: "",
                                        "no-caps": "",
                                        label: _ctx.proposal.labels.insertBelow,
                                        "data-assist-text-apply": "insert",
                                        onClick: $event => (_ctx.useProposal('insert'))
                                      }, null, 8, ["label", "onClick"])
                                    ], 64))
                                  : _createCommentVNode("", true),
                                _createVNode(_component_q_btn, {
                                  dense: "",
                                  flat: "",
                                  "no-caps": "",
                                  label: _ctx.proposal.labels.discard,
                                  "data-assist-text-apply": "discard",
                                  onClick: $event => (_ctx.proposal = null)
                                }, null, 8, ["label", "onClick"]),
                                (_ctx.proposal.key === 'translate' && _ctx.proposal.languages.length)
                                  ? (_openBlock(), _createElementBlock(_Fragment, { key: 1 }, [
                                      _createVNode(_component_q_space),
                                      _createVNode(_component_q_select, {
                                        dense: "",
                                        "options-dense": "",
                                        borderless: "",
                                        "emit-value": "",
                                        "map-options": "",
                                        style: {"min-width":"9em"},
                                        modelValue: _ctx.proposal.language,
                                        "onUpdate:modelValue": $event => ((_ctx.proposal.language) = $event),
                                        options: _ctx.proposal.languages,
                                        "option-value": "code",
                                        "option-label": "name",
                                        "aria-label": _ctx.proposal.labels.language,
                                        "data-assist-text-language": ""
                                      }, null, 8, ["modelValue", "onUpdate:modelValue", "options", "aria-label"]),
                                      _createVNode(_component_q_btn, {
                                        dense: "",
                                        flat: "",
                                        "no-caps": "",
                                        label: _ctx.proposal.labels.translateAgain,
                                        disable: _ctx.proposal.state === 'loading',
                                        "data-assist-text-apply": "again",
                                        onClick: _ctx.translateAgain
                                      }, null, 8, ["label", "disable", "onClick"])
                                    ], 64))
                                  : _createCommentVNode("", true)
                              ])
                            ], 8, ["data-state", "data-action"]))
                          : _createCommentVNode("", true),
                        (_ctx.isPlain)
                          ? (_openBlock(), _createElementBlock("textarea", {
                              key: 3,
                              ref: "plainArea",
                              id: _ctx.id ? _ctx.id + '_plain' : null,
                              class: "m-rich-text-plain",
                              style: _normalizeStyle({minHeight: _ctx.minHeight}),
                              value: _ctx.plainText,
                              readonly: _ctx.readonly,
                              disabled: _ctx.disable,
                              onInput: $event => (_ctx.onPlainInput($event.target.value)),
                              onKeydown: _ctx.plainKey,
                              onFocus: $event => {_ctx.plainFocused = true; _ctx.focused = true},
                              onBlur: $event => {_ctx.plainFocused = false; _ctx.focused = false}
                            }, null, 44, ["id", "value", "readonly", "disabled", "onInput", "onKeydown", "onFocus", "onBlur"]))
                          : _createCommentVNode("", true),
                        _withDirectives(_createElementVNode("div", {
                          ref: "content",
                          class: "m-rich-text-content",
                          style: _normalizeStyle({minHeight: _ctx.minHeight}),
                          onClick: _ctx.focusEnd
                        }, null, 12, ["onClick"]), [
                          [_vShow, !_ctx.isPlain]
                        ]),
                        (_ctx.state === 'loading')
                          ? (_openBlock(), _createElementBlock("div", {
                              key: 4,
                              class: "m-rich-text-loading m-muted text-caption q-px-sm"
                            }, _toDisplayString(_ctx.t('Loading the editor')), 1))
                          : _createCommentVNode("", true)
                      ], 2),
                      (_ctx.errorAttrs.error)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 1,
                            class: "text-negative text-caption q-px-sm"
                          }, _toDisplayString(_ctx.errorAttrs.errorMessage), 1))
                        : _createCommentVNode("", true),
                      _createElementVNode("input", {
                        type: "hidden",
                        name: _ctx.name,
                        value: _ctx.local,
                        form: _ctx.form
                      }, null, 8, ["name", "value", "form"]),
                      (_openBlock(), _createBlock(_Teleport, { to: "body" }, [
                        _withDirectives(_createElementVNode("div", {
                          ref: "mentionMenu",
                          class: "m-rich-text-mentions",
                          id: _ctx.uid + '-mentions',
                          role: "listbox"
                        }, [
                          _createVNode(_component_q_list, { dense: "" }, {
                            default: _withCtx(() => [
                              (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.mention.items, (item, index) => {
                                return (_openBlock(), _createBlock(_component_q_item, {
                                  key: item.id,
                                  clickable: "",
                                  active: index === _ctx.mention.index,
                                  role: "option",
                                  "aria-selected": index === _ctx.mention.index,
                                  onMousedown: _withModifiers(() => {}, ["prevent"]),
                                  onClick: $event => (_ctx.pickMention(index))
                                }, {
                                  default: _withCtx(() => [
                                    _createVNode(_component_q_item_section, {
                                      avatar: "",
                                      class: "m-rich-text-mention-avatar"
                                    }, {
                                      default: _withCtx(() => [
                                        _createVNode(_component_m_avatar, {
                                          name: item.label,
                                          image: item.image,
                                          size: "22px"
                                        }, null, 8, ["name", "image"])
                                      ]),
                                      _: 2
                                    }, 1024),
                                    _createVNode(_component_q_item_section, null, {
                                      default: _withCtx(() => [
                                        _createTextVNode(_toDisplayString(item.label), 1)
                                      ]),
                                      _: 2
                                    }, 1024)
                                  ]),
                                  _: 2
                                }, 1032, ["active", "aria-selected", "onMousedown", "onClick"]))
                              }), 128)),
                              (!_ctx.mention.items.length)
                                ? (_openBlock(), _createBlock(_component_q_item, { key: 0 }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_item_section, { class: "m-muted" }, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(_ctx.t(_ctx.mention.loading ? 'Searching' : 'No matches')), 1)
                                        ]),
                                        _: 1
                                      })
                                    ]),
                                    _: 1
                                  }))
                                : _createCommentVNode("", true)
                            ]),
                            _: 1
                          })
                        ], 8, ["id"]), [
                          [_vShow, _ctx.mention.open]
                        ])
                      ]))
                    ], 64))
              ], 10, ["data-state"]))
            }
        } },
        "m-scan-input": { hash: "b23a8c65", make: function (Vue) {
            const { resolveComponent: _resolveComponent, createVNode: _createVNode, toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, withCtx: _withCtx, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, mergeProps: _mergeProps, normalizeClass: _normalizeClass, createElementBlock: _createElementBlock, createElementVNode: _createElementVNode, renderList: _renderList, Fragment: _Fragment, resolveDirective: _resolveDirective, withDirectives: _withDirectives } = Vue

            return function render(_ctx, _cache) {
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_input = _resolveComponent("q-input")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_card_section = _resolveComponent("q-card-section")
              const _component_q_badge = _resolveComponent("q-badge")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item_label = _resolveComponent("q-item-label")
              const _component_q_chip = _resolveComponent("q-chip")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_card_actions = _resolveComponent("q-card-actions")
              const _component_q_card = _resolveComponent("q-card")
              const _component_q_dialog = _resolveComponent("q-dialog")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_openBlock(), _createElementBlock("div", { class: "m-scan-input" }, [
                _createVNode(_component_q_input, _mergeProps({
                  ref: "input",
                  dense: "",
                  outlined: "",
                  "stack-label": "",
                  "hide-bottom-space": "",
                  label: _ctx.label || undefined,
                  "model-value": _ctx.text,
                  "onUpdate:modelValue": _ctx.onInput,
                  for: _ctx.id,
                  name: _ctx.name + '_scanText',
                  form: _ctx.form,
                  size: _ctx.size,
                  maxlength: _ctx.maxlength,
                  disable: _ctx.disable,
                  loading: _ctx.loading,
                  placeholder: _ctx.placeholder || _ctx.L('Scan or type'),
                  "bg-color": _ctx.bg,
                  autocomplete: "off",
                  autocapitalize: "off",
                  spellcheck: "false",
                  "input-class": "m-scan-text",
                  onKeydown: _ctx.onKey
                }, _ctx.errorAttrs), {
                  prepend: _withCtx(() => [
                    _createVNode(_component_q_icon, {
                      name: "sym_o_barcode_scanner",
                      size: "xs"
                    })
                  ]),
                  default: _withCtx(() => [
                    (_ctx.tooltip)
                      ? (_openBlock(), _createBlock(_component_q_tooltip, { key: 0 }, {
                          default: _withCtx(() => [
                            _createTextVNode(_toDisplayString(_ctx.tooltip), 1)
                          ]),
                          _: 1
                        }))
                      : _createCommentVNode("", true)
                  ]),
                  _: 1
                }, 16, ["label", "model-value", "onUpdate:modelValue", "for", "name", "form", "size", "maxlength", "disable", "loading", "placeholder", "bg-color", "onKeydown"]),
                (_ctx.message)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 0,
                      class: _normalizeClass(["m-scan-message text-caption", _ctx.messageType ? 'text-' + _ctx.messageType : 'm-muted']),
                      role: "status"
                    }, _toDisplayString(_ctx.message), 3))
                  : _createCommentVNode("", true),
                (_ctx.pending)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 1,
                      class: "m-scan-confirm row items-center q-gutter-sm q-mt-xs"
                    }, [
                      _createElementVNode("div", { class: "col text-body2" }, _toDisplayString(_ctx.matchText(_ctx.pending.match)), 1),
                      _createVNode(_component_q_btn, {
                        unelevated: "",
                        "no-caps": "",
                        color: "primary",
                        icon: "check",
                        label: _ctx.L('Confirm'),
                        onClick: _ctx.confirmPending
                      }, null, 8, ["label", "onClick"]),
                      _createVNode(_component_q_btn, {
                        flat: "",
                        "no-caps": "",
                        label: _ctx.L('Cancel'),
                        onClick: _ctx.cancel
                      }, null, 8, ["label", "onClick"])
                    ]))
                  : _createCommentVNode("", true),
                _createVNode(_component_q_dialog, {
                  modelValue: _ctx.chooser,
                  "onUpdate:modelValue": $event => ((_ctx.chooser) = $event),
                  onHide: _ctx.onChooserHide
                }, {
                  default: _withCtx(() => [
                    _createVNode(_component_q_card, {
                      class: "m-scan-chooser",
                      style: {"min-width":"300px","max-width":"520px"}
                    }, {
                      default: _withCtx(() => [
                        _createVNode(_component_q_card_section, { class: "text-subtitle1" }, {
                          default: _withCtx(() => [
                            _createTextVNode(_toDisplayString(_ctx.L('Which one?')) + " ", 1),
                            _createElementVNode("span", { class: "text-mono" }, _toDisplayString(_ctx.last ? _ctx.last.text : ''), 1)
                          ]),
                          _: 1
                        }),
                        _createVNode(_component_q_list, { separator: "" }, {
                          default: _withCtx(() => [
                            (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.matches, (match, index) => {
                              return (_openBlock(), _createBlock(_component_q_item, {
                                key: match.identityType + ':' + match.id,
                                clickable: "",
                                onClick: $event => (_ctx.choose(match)),
                                class: "m-scan-choice"
                              }, {
                                default: _withCtx(() => [
                                  (index < 9)
                                    ? (_openBlock(), _createBlock(_component_q_item_section, {
                                        key: 0,
                                        avatar: ""
                                      }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_badge, {
                                            outline: "",
                                            color: "primary"
                                          }, {
                                            default: _withCtx(() => [
                                              _createTextVNode(_toDisplayString(index + 1), 1)
                                            ]),
                                            _: 2
                                          }, 1024)
                                        ]),
                                        _: 2
                                      }, 1024))
                                    : _createCommentVNode("", true),
                                  _createVNode(_component_q_item_section, null, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_item_label, null, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(match.label || match.id), 1)
                                        ]),
                                        _: 2
                                      }, 1024),
                                      (match.detail)
                                        ? (_openBlock(), _createBlock(_component_q_item_label, {
                                            key: 0,
                                            caption: ""
                                          }, {
                                            default: _withCtx(() => [
                                              _createTextVNode(_toDisplayString(match.detail), 1)
                                            ]),
                                            _: 2
                                          }, 1024))
                                        : _createCommentVNode("", true)
                                    ]),
                                    _: 2
                                  }, 1024),
                                  (match.identityType)
                                    ? (_openBlock(), _createBlock(_component_q_item_section, {
                                        key: 1,
                                        side: ""
                                      }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_chip, {
                                            dense: "",
                                            square: "",
                                            class: "m-tonal"
                                          }, {
                                            default: _withCtx(() => [
                                              _createTextVNode(_toDisplayString(match.identityType), 1)
                                            ]),
                                            _: 2
                                          }, 1024)
                                        ]),
                                        _: 2
                                      }, 1024))
                                    : _createCommentVNode("", true)
                                ]),
                                _: 2
                              }, 1032, ["onClick"]))
                            }), 128))
                          ]),
                          _: 1
                        }),
                        _createVNode(_component_q_card_actions, { align: "right" }, {
                          default: _withCtx(() => [
                            _withDirectives(_createVNode(_component_q_btn, {
                              flat: "",
                              "no-caps": "",
                              label: _ctx.L('Cancel')
                            }, null, 8, ["label"]), [
                              [_directive_close_popup]
                            ])
                          ]),
                          _: 1
                        })
                      ]),
                      _: 1
                    })
                  ]),
                  _: 1
                }, 8, ["modelValue", "onUpdate:modelValue", "onHide"])
              ]))
            }
        } },
        "m-screen-context": { hash: "fcdf7cd5", make: function (Vue) {
            const { openBlock: _openBlock, createElementBlock: _createElementBlock } = Vue

            return function render(_ctx, _cache) {
              return (_openBlock(), _createElementBlock("span", { style: {"display":"none"} }))
            }
        } },
        "m-script": { hash: "ddf09c45", make: function (Vue) {
            const { renderSlot: _renderSlot, openBlock: _openBlock, createElementBlock: _createElementBlock } = Vue

            return function render(_ctx, _cache) {
              return (_openBlock(), _createElementBlock("div", {
                type: _ctx.type,
                style: {"display":"none"}
              }, [
                _renderSlot(_ctx.$slots, "default")
              ], 8, ["type"]))
            }
        } },
        "m-shell-assist": { hash: "5e9209d1", make: function (Vue) {
            const { resolveComponent: _resolveComponent, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, Teleport: _Teleport, withCtx: _withCtx, createVNode: _createVNode, withModifiers: _withModifiers, toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, createElementBlock: _createElementBlock, Fragment: _Fragment, normalizeClass: _normalizeClass } = Vue

            return function render(_ctx, _cache) {
              const _component_m_assist_body = _resolveComponent("m-assist-body")
              const _component_q_drawer = _resolveComponent("q-drawer")
              const _component_q_btn_toggle = _resolveComponent("q-btn-toggle")
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_btn = _resolveComponent("q-btn")

              return (_openBlock(), _createElementBlock(_Fragment, null, [
                _createVNode(_component_q_drawer, {
                  modelValue: _ctx.open,
                  "onUpdate:modelValue": $event => ((_ctx.open) = $event),
                  side: "right",
                  bordered: "",
                  persistent: "",
                  width: _ctx.width,
                  breakpoint: 0,
                  overlay: _ctx.overlay,
                  class: "m-assist",
                  id: "m-assist-drawer",
                  "data-assist-drawer": ""
                }, {
                  default: _withCtx(() => [
                    (_openBlock(), _createBlock(_Teleport, {
                      to: _ctx.floatTarget || 'body',
                      disabled: !_ctx.floatTarget
                    }, [
                      (_ctx.s.mounted)
                        ? (_openBlock(), _createBlock(_component_m_assist_body, {
                            key: 0,
                            floated: !!_ctx.floatTarget
                          }, null, 8, ["floated"]))
                        : _createCommentVNode("", true)
                    ], 8, ["to", "disabled"]))
                  ]),
                  _: 1
                }, 8, ["modelValue", "onUpdate:modelValue", "width", "overlay"]),
                (_ctx.s.folded && _ctx.phone)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 0,
                      id: "m-assist-pill",
                      class: _normalizeClass(["m-assist-pill row items-center no-wrap q-pa-xs shadow-4 rounded-borders", _ctx.$q.dark.isActive ? 'bg-grey-10' : 'bg-white']),
                      "data-assist-self": "",
                      role: "status",
                      style: {"position":"fixed","left":"8px","right":"8px","bottom":"8px","z-index":"3000"},
                      onClick: _ctx.unfold
                    }, [
                      (_ctx.s.folded === 'canvas')
                        ? (_openBlock(), _createBlock(_component_q_btn_toggle, {
                            key: 0,
                            "model-value": 'canvas',
                            dense: "",
                            unelevated: "",
                            "no-caps": "",
                            class: "col",
                            "toggle-color": "primary",
                            spread: "",
                            "data-assist-canvas-tabs": "",
                            options: [{label: _ctx.labels.chat, value: 'chat', attrs: {'data-assist-tab': 'chat'}}, {label: _ctx.labels.canvas, value: 'canvas', attrs: {'data-assist-tab': 'canvas'}}],
                            "onUpdate:modelValue": (tab) => tab === 'chat' && _ctx.unfold(),
                            onClick: _withModifiers(() => {}, ["stop"])
                          }, null, 8, ["options", "onUpdate:modelValue", "onClick"]))
                        : (_openBlock(), _createElementBlock(_Fragment, { key: 1 }, [
                            _createVNode(_component_q_icon, {
                              name: "sym_o_auto_awesome",
                              color: "primary",
                              size: "sm",
                              class: "q-mx-xs"
                            }),
                            _createElementVNode("div", {
                              class: "col text-caption",
                              "data-assist-pill-status": ""
                            }, [
                              _createElementVNode("div", { class: "ellipsis" }, _toDisplayString(_ctx.pillText), 1),
                              (_ctx.confirmReturn)
                                ? (_openBlock(), _createElementBlock("div", {
                                    key: 0,
                                    class: "text-warning"
                                  }, _toDisplayString(_ctx.labels.returnEdited), 1))
                                : _createCommentVNode("", true)
                            ]),
                            (_ctx.handoff)
                              ? (_openBlock(), _createElementBlock(_Fragment, { key: 0 }, [
                                  _createVNode(_component_q_btn, {
                                    dense: "",
                                    flat: "",
                                    "no-caps": "",
                                    color: "primary",
                                    label: _ctx.confirmReturn ? _ctx.labels.saveAnyway : _ctx.labels.letAssistSave,
                                    loading: _ctx.handoff.status === 'returning',
                                    "data-assist-pill-action": "return",
                                    onClick: _withModifiers(_ctx.returnIt, ["stop"])
                                  }, null, 8, ["label", "loading", "onClick"]),
                                  _createVNode(_component_q_btn, {
                                    dense: "",
                                    flat: "",
                                    "no-caps": "",
                                    label: _ctx.labels.skip,
                                    loading: _ctx.handoff.status === 'abandoning',
                                    "data-assist-pill-action": "skip",
                                    onClick: _withModifiers(_ctx.skipIt, ["stop"])
                                  }, null, 8, ["label", "loading", "onClick"])
                                ], 64))
                              : _createCommentVNode("", true),
                            _createVNode(_component_q_btn, {
                              dense: "",
                              flat: "",
                              round: "",
                              icon: "sym_o_expand_less",
                              "aria-label": _ctx.labels.open,
                              "data-assist-pill-action": "open",
                              onClick: _withModifiers(_ctx.unfold, ["stop"])
                            }, null, 8, ["aria-label", "onClick"])
                          ], 64))
                    ], 10, ["onClick"]))
                  : _createCommentVNode("", true)
              ], 64))
            }
        } },
        "m-shell-keys": { hash: "7bb1d715", make: function (Vue) {
            const { renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, createVNode: _createVNode, createBlock: _createBlock } = Vue

            return function render(_ctx, _cache) {
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_list = _resolveComponent("q-list")
              const _component_m_dialog = _resolveComponent("m-dialog")

              return (_openBlock(), _createBlock(_component_m_dialog, {
                "model-value": _ctx.$root.keysHelpShow,
                "onUpdate:modelValue": $event => (_ctx.$root.keysHelpShow = $event),
                id: "m-keys-help",
                title: _ctx.$root.labels.keyboardShortcuts,
                width: "520"
              }, {
                default: _withCtx(() => [
                  (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.groups, (group) => {
                    return (_openBlock(), _createElementBlock("div", {
                      key: group.scope,
                      class: "q-mb-md"
                    }, [
                      _createElementVNode("div", { class: "text-subtitle2 q-mb-xs" }, _toDisplayString(group.title), 1),
                      _createVNode(_component_q_list, {
                        dense: "",
                        bordered: "",
                        separator: "",
                        class: "rounded-borders"
                      }, {
                        default: _withCtx(() => [
                          (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(group.entries, (entry) => {
                            return (_openBlock(), _createBlock(_component_q_item, {
                              key: entry.keys
                            }, {
                              default: _withCtx(() => [
                                _createVNode(_component_q_item_section, null, {
                                  default: _withCtx(() => [
                                    _createTextVNode(_toDisplayString(entry.label), 1)
                                  ]),
                                  _: 2
                                }, 1024),
                                _createVNode(_component_q_item_section, { side: "" }, {
                                  default: _withCtx(() => [
                                    _createElementVNode("span", { class: "m-kbd" }, _toDisplayString(entry.keys), 1)
                                  ]),
                                  _: 2
                                }, 1024)
                              ]),
                              _: 2
                            }, 1024))
                          }), 128))
                        ]),
                        _: 2
                      }, 1024)
                    ]))
                  }), 128))
                ]),
                _: 1
              }, 8, ["model-value", "onUpdate:modelValue", "title"]))
            }
        } },
        "m-shell-palette": { hash: "da0939d1", make: function (Vue) {
            const { resolveComponent: _resolveComponent, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, withCtx: _withCtx, createVNode: _createVNode, createElementVNode: _createElementVNode, renderList: _renderList, Fragment: _Fragment, createElementBlock: _createElementBlock, toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, normalizeClass: _normalizeClass } = Vue

            return function render(_ctx, _cache) {
              const _component_q_spinner = _resolveComponent("q-spinner")
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_m_text_line = _resolveComponent("m-text-line")
              const _component_q_separator = _resolveComponent("q-separator")
              const _component_q_item_label = _resolveComponent("q-item-label")
              const _component_m_menu_icon = _resolveComponent("m-menu-icon")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_card = _resolveComponent("q-card")
              const _component_q_dialog = _resolveComponent("q-dialog")

              return (_openBlock(), _createBlock(_component_q_dialog, {
                "model-value": _ctx.$root.paletteOpen,
                "onUpdate:modelValue": $event => (_ctx.$root.paletteOpen = $event),
                position: "top",
                onShow: _ctx.onShow
              }, {
                default: _withCtx(() => [
                  _createVNode(_component_q_card, {
                    id: "m-palette",
                    flat: "",
                    bordered: "",
                    class: "m-palette column no-wrap"
                  }, {
                    default: _withCtx(() => [
                      _createElementVNode("div", { class: "q-pa-sm" }, [
                        _createVNode(_component_m_text_line, {
                          modelValue: _ctx.text,
                          "onUpdate:modelValue": $event => ((_ctx.text) = $event),
                          id: "m-palette-input",
                          name: "paletteText",
                          placeholder: _ctx.$root.labels.paletteHint,
                          onKeydown: _ctx.onKey
                        }, {
                          append: _withCtx(() => [
                            (_ctx.searching)
                              ? (_openBlock(), _createBlock(_component_q_spinner, {
                                  key: 0,
                                  size: "xs",
                                  color: "grey-6"
                                }))
                              : (_openBlock(), _createBlock(_component_q_icon, {
                                  key: 1,
                                  name: "sym_o_search",
                                  size: "xs"
                                }))
                          ]),
                          _: 1
                        }, 8, ["modelValue", "onUpdate:modelValue", "placeholder", "onKeydown"])
                      ]),
                      _createVNode(_component_q_separator),
                      _createElementVNode("div", {
                        ref: "results",
                        class: "col scroll m-palette-results"
                      }, [
                        _createVNode(_component_q_list, {
                          dense: "",
                          class: "q-pb-sm"
                        }, {
                          default: _withCtx(() => [
                            (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.groups, (group) => {
                              return (_openBlock(), _createElementBlock(_Fragment, {
                                key: group.key
                              }, [
                                _createVNode(_component_q_item_label, {
                                  header: "",
                                  class: "q-pt-sm q-pb-xs text-weight-medium"
                                }, {
                                  default: _withCtx(() => [
                                    _createTextVNode(_toDisplayString(group.label), 1)
                                  ]),
                                  _: 2
                                }, 1024),
                                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(group.rows, (row) => {
                                  return (_openBlock(), _createBlock(_component_q_item, {
                                    key: group.key + '_' + row.index,
                                    clickable: "",
                                    active: row.index === _ctx.selected,
                                    "active-class": "m-palette-active",
                                    "data-index": row.index,
                                    onClick: $event => (_ctx.open(row, $event)),
                                    onMousemove: $event => (_ctx.selected = row.index)
                                  }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_item_section, {
                                        avatar: "",
                                        class: "m-palette-icon"
                                      }, {
                                        default: _withCtx(() => [
                                          (row.icon || (row.image && row.imageType === 'icon'))
                                            ? (_openBlock(), _createBlock(_component_m_menu_icon, {
                                                key: 0,
                                                name: row.icon || row.image,
                                                size: "xs"
                                              }, null, 8, ["name"]))
                                            : (row.image)
                                              ? (_openBlock(), _createElementBlock("img", {
                                                  key: 1,
                                                  src: row.image,
                                                  alt: "",
                                                  width: "18",
                                                  class: "invertible"
                                                }, null, 8, ["src"]))
                                              : (_openBlock(), _createBlock(_component_q_icon, {
                                                  key: 2,
                                                  name: "sym_o_chevron_right",
                                                  size: "xs"
                                                }))
                                        ]),
                                        _: 2
                                      }, 1024),
                                      _createVNode(_component_q_item_section, null, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_item_label, {
                                            lines: "1",
                                            class: _normalizeClass({'text-primary': row.more})
                                          }, {
                                            default: _withCtx(() => [
                                              _createTextVNode(_toDisplayString(row.title), 1)
                                            ]),
                                            _: 2
                                          }, 1032, ["class"]),
                                          (row.subtitle)
                                            ? (_openBlock(), _createBlock(_component_q_item_label, {
                                                key: 0,
                                                caption: "",
                                                lines: "1"
                                              }, {
                                                default: _withCtx(() => [
                                                  _createTextVNode(_toDisplayString(row.subtitle), 1)
                                                ]),
                                                _: 2
                                              }, 1024))
                                            : _createCommentVNode("", true)
                                        ]),
                                        _: 2
                                      }, 1024)
                                    ]),
                                    _: 2
                                  }, 1032, ["active", "data-index", "onClick", "onMousemove"]))
                                }), 128))
                              ], 64))
                            }), 128)),
                            (!_ctx.rows.length && !_ctx.searching)
                              ? (_openBlock(), _createBlock(_component_q_item, { key: 0 }, {
                                  default: _withCtx(() => [
                                    _createVNode(_component_q_item_section, { class: "m-muted" }, {
                                      default: _withCtx(() => [
                                        _createTextVNode(_toDisplayString(_ctx.query.text ? _ctx.$root.labels.noResults : _ctx.$root.labels.paletteEmpty), 1)
                                      ]),
                                      _: 1
                                    })
                                  ]),
                                  _: 1
                                }))
                              : _createCommentVNode("", true)
                          ]),
                          _: 1
                        })
                      ], 512),
                      _createVNode(_component_q_separator, { class: "gt-xs" }),
                      _createElementVNode("div", { class: "row items-center q-px-sm q-py-xs text-caption m-muted gt-xs" }, _toDisplayString(_ctx.hint), 1)
                    ]),
                    _: 1
                  })
                ]),
                _: 1
              }, 8, ["model-value", "onUpdate:modelValue", "onShow"]))
            }
        } },
        "m-shell-quick-create": { hash: "dca2cdd9", make: function (Vue) {
            const { resolveComponent: _resolveComponent, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, withCtx: _withCtx } = Vue

            return function render(_ctx, _cache) {
              const _component_m_dynamic_container = _resolveComponent("m-dynamic-container")
              const _component_m_dialog = _resolveComponent("m-dialog")

              return (_openBlock(), _createBlock(_component_m_dialog, {
                "model-value": _ctx.$root.quickCreateShow,
                "onUpdate:modelValue": $event => (_ctx.$root.quickCreateShow = $event),
                id: "m-quick-create",
                title: _ctx.$root.quickCreateTitle,
                width: "560",
                onOnShow: _ctx.onShow,
                onOnHide: _ctx.onHide
              }, {
                default: _withCtx(() => [
                  (_ctx.$root.quickCreateShow && _ctx.$root.quickCreateUrl)
                    ? (_openBlock(), _createBlock(_component_m_dynamic_container, {
                        key: 0,
                        id: "m-quick-create-body",
                        url: _ctx.$root.quickCreateUrl
                      }, null, 8, ["url"]))
                    : _createCommentVNode("", true)
                ]),
                _: 1
              }, 8, ["model-value", "onUpdate:modelValue", "title", "onOnShow", "onOnHide"]))
            }
        } },
        "m-shell-tray": { hash: "ee4a4693", make: function (Vue) {
            const { renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, createBlock: _createBlock, createCommentVNode: _createCommentVNode, createVNode: _createVNode, createElementVNode: _createElementVNode, vShow: _vShow, withDirectives: _withDirectives, Teleport: _Teleport } = Vue

            return function render(_ctx, _cache) {
              const _component_q_badge = _resolveComponent("q-badge")
              const _component_q_tab = _resolveComponent("q-tab")
              const _component_q_tabs = _resolveComponent("q-tabs")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_separator = _resolveComponent("q-separator")
              const _component_m_dynamic_container = _resolveComponent("m-dynamic-container")
              const _component_q_card = _resolveComponent("q-card")
              const _component_q_page_sticky = _resolveComponent("q-page-sticky")

              return (_ctx.$root.trayMounted)
                ? _withDirectives((_openBlock(), _createBlock(_component_q_page_sticky, {
                    key: 0,
                    position: "right",
                    expand: "",
                    class: "m-tray-sticky"
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_card, {
                        id: "m-tray",
                        flat: "",
                        bordered: "",
                        square: "",
                        class: "m-tray column no-wrap"
                      }, {
                        default: _withCtx(() => [
                          _createElementVNode("div", { class: "row items-center no-wrap q-pl-xs" }, [
                            _createVNode(_component_q_tabs, {
                              "model-value": _ctx.$root.trayTab,
                              "onUpdate:modelValue": $event => (_ctx.$root.openTray($event)),
                              dense: "",
                              "no-caps": "",
                              "inline-label": "",
                              "narrow-indicator": "",
                              align: "left",
                              class: "col text-grey-7",
                              "active-color": "primary",
                              "indicator-color": "primary"
                            }, {
                              default: _withCtx(() => [
                                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.$root.trayDockedTabs, (tab) => {
                                  return (_openBlock(), _createBlock(_component_q_tab, {
                                    key: tab.key,
                                    name: tab.key,
                                    icon: tab.icon,
                                    label: tab.label
                                  }, {
                                    default: _withCtx(() => [
                                      (_ctx.$root.countOf(tab.key))
                                        ? (_openBlock(), _createBlock(_component_q_badge, {
                                            key: 0,
                                            color: "negative",
                                            rounded: "",
                                            floating: ""
                                          }, {
                                            default: _withCtx(() => [
                                              _createTextVNode(_toDisplayString(_ctx.$root.countText(tab.key)), 1)
                                            ]),
                                            _: 2
                                          }, 1024))
                                        : _createCommentVNode("", true)
                                    ]),
                                    _: 2
                                  }, 1032, ["name", "icon", "label"]))
                                }), 128))
                              ]),
                              _: 1
                            }, 8, ["model-value", "onUpdate:modelValue"]),
                            (_ctx.canFloat)
                              ? (_openBlock(), _createBlock(_component_q_btn, {
                                  key: 0,
                                  flat: "",
                                  round: "",
                                  dense: "",
                                  icon: "sym_o_picture_in_picture_alt",
                                  id: "m-tray-undock",
                                  "aria-label": _ctx.$root.labels.undockTab,
                                  onClick: $event => (_ctx.$root.undockTrayTab(_ctx.$root.trayTab))
                                }, {
                                  default: _withCtx(() => [
                                    _createVNode(_component_q_tooltip, null, {
                                      default: _withCtx(() => [
                                        _createTextVNode(_toDisplayString(_ctx.$root.labels.undockTab), 1)
                                      ]),
                                      _: 1
                                    })
                                  ]),
                                  _: 1
                                }, 8, ["aria-label", "onClick"]))
                              : _createCommentVNode("", true),
                            _createVNode(_component_q_btn, {
                              flat: "",
                              round: "",
                              dense: "",
                              icon: "sym_o_close",
                              "aria-label": _ctx.$root.labels.closeTray,
                              onClick: $event => (_ctx.$root.closeTray())
                            }, {
                              default: _withCtx(() => [
                                _createVNode(_component_q_tooltip, null, {
                                  default: _withCtx(() => [
                                    _createTextVNode(_toDisplayString(_ctx.$root.labels.closeTray), 1)
                                  ]),
                                  _: 1
                                })
                              ]),
                              _: 1
                            }, 8, ["aria-label", "onClick"])
                          ]),
                          _createVNode(_component_q_separator),
                          (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.$root.trayTabs, (tab) => {
                            return (_openBlock(), _createBlock(_Teleport, {
                              key: tab.key,
                              to: _ctx.$root.trayFloatTarget(tab.key) || 'body',
                              disabled: !_ctx.$root.trayFloatTarget(tab.key)
                            }, [
                              _withDirectives(_createElementVNode("div", {
                                ref_for: true,
                                ref: (el) => { _ctx.bodies[tab.key] = el; },
                                class: "col scroll q-pa-sm m-tray-body",
                                "data-tray-tab": tab.key,
                                onScroll: $event => (_ctx.onScroll(tab.key, $event))
                              }, [
                                (_ctx.$root.trayLoaded[tab.key])
                                  ? (_openBlock(), _createBlock(_component_m_dynamic_container, {
                                      key: 0,
                                      ref_for: true,
                                      ref: (vm) => { _ctx.containers[tab.key] = vm; },
                                      id: 'm-tray-' + tab.key,
                                      url: tab.loadUrl
                                    }, null, 8, ["id", "url"]))
                                  : _createCommentVNode("", true)
                              ], 40, ["data-tray-tab", "onScroll"]), [
                                [_vShow, _ctx.$root.trayTab === tab.key || _ctx.$root.trayFloating[tab.key]]
                              ])
                            ], 8, ["to", "disabled"]))
                          }), 128))
                        ]),
                        _: 1
                      })
                    ]),
                    _: 1
                  }, 512)), [
                    [_vShow, _ctx.$root.trayOpen && _ctx.$root.trayDockedTabs.length]
                  ])
                : _createCommentVNode("", true)
            }
        } },
        "m-status-bar": { hash: "161da308", make: function (Vue) {
            const { renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, resolveComponent: _resolveComponent, createBlock: _createBlock, createCommentVNode: _createCommentVNode, toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, mergeProps: _mergeProps, withCtx: _withCtx, createVNode: _createVNode, createElementVNode: _createElementVNode } = Vue

            return function render(_ctx, _cache) {
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_chip = _resolveComponent("q-chip")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_m_form = _resolveComponent("m-form")

              return (_openBlock(), _createElementBlock("div", {
                class: "m-status-bar row items-center",
                id: _ctx.id,
                "data-status": _ctx.view.current ? _ctx.view.current.statusId : null
              }, [
                _createElementVNode("div", { class: "m-status-stages row items-center" }, [
                  (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.view.stages, (stage, index) => {
                    return (_openBlock(), _createElementBlock(_Fragment, {
                      key: stage.statusId + ':' + index
                    }, [
                      index
                        ? (_openBlock(), _createBlock(_component_q_icon, {
                            key: 0,
                            name: "sym_o_chevron_right",
                            size: "xs",
                            class: "m-muted m-status-sep"
                          }))
                        : _createCommentVNode("", true),
                      _createVNode(_component_q_chip, _mergeProps({
                        dense: "",
                        square: "",
                        ripple: false
                      }, { ref_for: true }, stage.chip, {
                        "data-stage": stage.statusId,
                        "data-state": stage.state
                      }), {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(stage.label), 1)
                        ]),
                        _: 2
                      }, 1040, ["data-stage", "data-state"])
                    ], 64))
                  }), 128))
                ]),
                (_ctx.action && _ctx.view.buttons.length)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 0,
                      class: "m-status-actions row items-center"
                    }, [
                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.view.buttons, (item) => {
                        return (_openBlock(), _createBlock(_component_m_form, {
                          key: item.toStatusId,
                          action: _ctx.action,
                          "fields-initial": _ctx.fieldsOf(item),
                          class: "m-status-form"
                        }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_btn, _mergeProps({
                              dense: "",
                              "no-caps": "",
                              unelevated: "",
                              type: "submit"
                            }, { ref_for: true }, item.button, {
                              label: item.label,
                              "data-confirm": item.confirm,
                              "data-to-status": item.toStatusId,
                              "data-shortcut": _ctx.keys[item.toStatusId] || undefined,
                              "aria-keyshortcuts": _ctx.keys[item.toStatusId] ? _ctx.moqui.keymap.shortcutAria(_ctx.keys[item.toStatusId]) : undefined
                            }), {
                              default: _withCtx(() => [
                                (_ctx.keys[item.toStatusId])
                                  ? (_openBlock(), _createElementBlock("span", {
                                      key: 0,
                                      class: "m-kbd m-shortcut",
                                      "aria-hidden": "true"
                                    }, _toDisplayString(_ctx.keys[item.toStatusId]), 1))
                                  : _createCommentVNode("", true)
                              ]),
                              _: 2
                            }, 1040, ["label", "data-confirm", "data-to-status", "data-shortcut", "aria-keyshortcuts"])
                          ]),
                          _: 2
                        }, 1032, ["action", "fields-initial"]))
                      }), 128))
                    ]))
                  : _createCommentVNode("", true)
              ], 8, ["id", "data-status"]))
            }
        } },
        "m-stylesheet": { hash: "e8119ca2", make: function (Vue) {
            const { openBlock: _openBlock, createElementBlock: _createElementBlock } = Vue

            return function render(_ctx, _cache) {
              return (_openBlock(), _createElementBlock("div", {
                type: _ctx.type,
                style: {"display":"none"}
              }, null, 8, ["type"]))
            }
        } },
        "m-subscreens-active": { hash: "7ff40e7b", make: function (Vue) {
            const { resolveDynamicComponent: _resolveDynamicComponent, openBlock: _openBlock, createBlock: _createBlock } = Vue

            return function render(_ctx, _cache) {
              return (_openBlock(), _createBlock(_resolveDynamicComponent(_ctx.activeComponent), {
                key: _ctx.useKey,
                style: {"height":"100%","width":"100%"}
              }))
            }
        } },
        "m-subscreens-menu": { hash: "7c3c0f81", make: function (Vue) {
            const { renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, resolveComponent: _resolveComponent, withModifiers: _withModifiers, createBlock: _createBlock, withCtx: _withCtx, createVNode: _createVNode, createCommentVNode: _createCommentVNode } = Vue

            return function render(_ctx, _cache) {
              const _component_q_tab = _resolveComponent("q-tab")
              const _component_q_tabs = _resolveComponent("q-tabs")
              const _component_q_separator = _resolveComponent("q-separator")

              return (_ctx.subscreens.length > 1)
                ? (_openBlock(), _createElementBlock("div", { key: 0 }, [
                    _createVNode(_component_q_tabs, {
                      dense: "",
                      "no-caps": "",
                      align: "left",
                      "narrow-indicator": "",
                      "inline-label": "",
                      class: "text-grey-7",
                      "active-color": "primary",
                      "indicator-color": "primary",
                      "model-value": _ctx.activeTab
                    }, {
                      default: _withCtx(() => [
                        (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.subscreens, (tab) => {
                          return (_openBlock(), _createBlock(_component_q_tab, {
                            key: tab.name,
                            name: tab.name,
                            label: tab.title,
                            disable: tab.disableLink,
                            onClick: _withModifiers($event => (_ctx.goTo(tab.pathWithParams)), ["prevent"])
                          }, null, 8, ["name", "label", "disable", "onClick"]))
                        }), 128))
                      ]),
                      _: 1
                    }, 8, ["model-value"]),
                    _createVNode(_component_q_separator, { class: "q-mb-md" })
                  ]))
                : _createCommentVNode("", true)
            }
        } },
        "m-subscreens-panel": { hash: "3c7bfb94", make: function (Vue) {
            const { resolveComponent: _resolveComponent, createVNode: _createVNode, openBlock: _openBlock, createElementBlock: _createElementBlock } = Vue

            return function render(_ctx, _cache) {
              const _component_m_subscreens_tabs = _resolveComponent("m-subscreens-tabs")
              const _component_m_subscreens_active = _resolveComponent("m-subscreens-active")

              return (_openBlock(), _createElementBlock("div", null, [
                _createVNode(_component_m_subscreens_tabs),
                _createVNode(_component_m_subscreens_active)
              ]))
            }
        } },
        "m-subscreens-stack": { hash: "88266d7b", make: function (Vue) {
            const { resolveComponent: _resolveComponent, createVNode: _createVNode, withCtx: _withCtx, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, createElementBlock: _createElementBlock } = Vue

            return function render(_ctx, _cache) {
              const _component_q_breadcrumbs_el = _resolveComponent("q-breadcrumbs-el")
              const _component_q_breadcrumbs = _resolveComponent("q-breadcrumbs")
              const _component_m_subscreens_active = _resolveComponent("m-subscreens-active")

              return (_openBlock(), _createElementBlock("div", {
                class: "m-stack",
                id: _ctx.id
              }, [
                (_ctx.stacked)
                  ? (_openBlock(), _createBlock(_component_q_breadcrumbs, {
                      key: 0,
                      class: "m-stack-crumbs q-mb-sm",
                      "active-color": "grey-8"
                    }, {
                      default: _withCtx(() => [
                        _createVNode(_component_q_breadcrumbs_el, {
                          icon: "arrow_back",
                          label: _ctx.base.title,
                          class: "cursor-pointer text-primary",
                          onClick: $event => (_ctx.goTo(_ctx.base))
                        }, null, 8, ["label", "onClick"]),
                        _createVNode(_component_q_breadcrumbs_el, {
                          label: _ctx.active.title,
                          class: "text-weight-medium"
                        }, null, 8, ["label"])
                      ]),
                      _: 1
                    }))
                  : _createCommentVNode("", true),
                _createVNode(_component_m_subscreens_active)
              ], 8, ["id"]))
            }
        } },
        "m-subscreens-wizard": { hash: "696f3b67", make: function (Vue) {
            const { renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, resolveComponent: _resolveComponent, createBlock: _createBlock, withCtx: _withCtx, createCommentVNode: _createCommentVNode, createVNode: _createVNode, toDisplayString: _toDisplayString, createElementVNode: _createElementVNode } = Vue

            return function render(_ctx, _cache) {
              const _component_q_step = _resolveComponent("q-step")
              const _component_q_stepper = _resolveComponent("q-stepper")
              const _component_m_subscreens_active = _resolveComponent("m-subscreens-active")
              const _component_q_spinner = _resolveComponent("q-spinner")
              const _component_q_inner_loading = _resolveComponent("q-inner-loading")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_space = _resolveComponent("q-space")

              return (_openBlock(), _createElementBlock("div", {
                class: "m-wizard",
                id: _ctx.id,
                "data-step": _ctx.activeName,
                "data-step-form": _ctx.hasForm ? 'true' : 'false',
                "data-forms": _ctx.forms.length
              }, [
                (_ctx.steps.length)
                  ? (_openBlock(), _createBlock(_component_q_stepper, {
                      key: 0,
                      "model-value": _ctx.activeName,
                      flat: "",
                      bordered: "",
                      "header-nav": "",
                      class: "m-wizard-stepper",
                      "active-color": "primary",
                      "done-color": "primary",
                      "alternative-labels": _ctx.$q.screen.lt.sm,
                      "onUpdate:modelValue": _ctx.headerTo
                    }, {
                      default: _withCtx(() => [
                        (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.steps, (step, index) => {
                          return (_openBlock(), _createBlock(_component_q_step, {
                            key: step.name,
                            name: step.name,
                            title: step.title,
                            done: index < _ctx.activeIndex,
                            "header-nav": index < _ctx.activeIndex,
                            disable: _ctx.submitting && index < _ctx.activeIndex,
                            prefix: step.imageType === 'icon' && step.image ? undefined : String(index + 1),
                            icon: step.imageType === 'icon' && step.image ? step.image : undefined,
                            "data-step": step.name
                          }, null, 8, ["name", "title", "done", "header-nav", "disable", "prefix", "icon", "data-step"]))
                        }), 128))
                      ]),
                      _: 1
                    }, 8, ["model-value", "alternative-labels", "onUpdate:modelValue"]))
                  : _createCommentVNode("", true),
                _createElementVNode("div", {
                  ref: "body",
                  class: "m-wizard-body"
                }, [
                  _createVNode(_component_m_subscreens_active),
                  _createVNode(_component_q_inner_loading, {
                    showing: _ctx.submitting,
                    class: "m-wizard-working"
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_spinner, {
                        color: "primary",
                        size: "40px"
                      }),
                      _createElementVNode("div", {
                        class: "text-caption m-muted q-mt-sm",
                        textContent: _toDisplayString(_ctx.workingLabel)
                      }, null, 8, ["textContent"])
                    ]),
                    _: 1
                  }, 8, ["showing"])
                ], 512),
                (_ctx.steps.length)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 1,
                      class: "m-wizard-nav row items-center q-gutter-sm"
                    }, [
                      (_ctx.activeIndex > 0)
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 0,
                            unelevated: "",
                            "no-caps": "",
                            class: "m-btn-tonal m-wizard-back",
                            icon: "arrow_back",
                            label: _ctx.backLabel,
                            disable: _ctx.submitting,
                            onClick: _ctx.back
                          }, null, 8, ["label", "disable", "onClick"]))
                        : _createCommentVNode("", true),
                      _createVNode(_component_q_space),
                      (!_ctx.isLast || _ctx.hasForm)
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 1,
                            unelevated: "",
                            "no-caps": "",
                            color: "primary",
                            class: "m-wizard-next",
                            "icon-right": _ctx.isLast ? 'check' : 'arrow_forward',
                            label: _ctx.isLast ? _ctx.finishLabel : _ctx.nextLabel,
                            loading: _ctx.submitting,
                            onClick: _ctx.next
                          }, null, 8, ["icon-right", "label", "loading", "onClick"]))
                        : _createCommentVNode("", true)
                    ]))
                  : _createCommentVNode("", true)
              ], 8, ["id", "data-step", "data-step-form", "data-forms"]))
            }
        } },
        "m-terminal-button": { hash: "fb6c0585", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, createVNode: _createVNode, renderList: _renderList, Fragment: _Fragment, createElementBlock: _createElementBlock, normalizeClass: _normalizeClass, createElementVNode: _createElementVNode, resolveDirective: _resolveDirective, withDirectives: _withDirectives } = Vue

            return function render(_ctx, _cache) {
              const _component_q_badge = _resolveComponent("q-badge")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item_label = _resolveComponent("q-item-label")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_separator = _resolveComponent("q-separator")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_menu = _resolveComponent("q-menu")
              const _component_q_btn = _resolveComponent("q-btn")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_ctx.running.length)
                ? (_openBlock(), _createBlock(_component_q_btn, {
                    key: 0,
                    flat: "",
                    round: "",
                    dense: "",
                    icon: "sym_o_terminal",
                    id: "m-terminal-button",
                    "aria-label": _ctx.labels.terminal
                  }, {
                    default: _withCtx(() => [
                      (_ctx.attention)
                        ? (_openBlock(), _createBlock(_component_q_badge, {
                            key: 0,
                            color: "warning",
                            floating: "",
                            rounded: ""
                          }, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.attention), 1)
                            ]),
                            _: 1
                          }))
                        : _createCommentVNode("", true),
                      _createVNode(_component_q_tooltip, null, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.labels.terminal), 1)
                        ]),
                        _: 1
                      }),
                      _createVNode(_component_q_menu, { onBeforeShow: _ctx.refresh }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_list, {
                            dense: "",
                            style: {"min-width":"260px"}
                          }, {
                            default: _withCtx(() => [
                              (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.running, (id) => {
                                return _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                  key: id,
                                  clickable: "",
                                  onClick: $event => (_ctx.show(id)),
                                  "data-terminal-session": id
                                }, {
                                  default: _withCtx(() => [
                                    _createVNode(_component_q_item_section, {
                                      avatar: "",
                                      style: {"min-width":"0"}
                                    }, {
                                      default: _withCtx(() => [
                                        _createElementVNode("span", {
                                          class: _normalizeClass(["m-terminal-dot", _ctx.dot(id)])
                                        }, null, 2)
                                      ]),
                                      _: 2
                                    }, 1024),
                                    _createVNode(_component_q_item_section, null, {
                                      default: _withCtx(() => [
                                        _createVNode(_component_q_item_label, { class: "ellipsis" }, {
                                          default: _withCtx(() => [
                                            _createTextVNode(_toDisplayString(_ctx.state.sessions[id].title || id), 1)
                                          ]),
                                          _: 2
                                        }, 1024),
                                        (_ctx.state.sessions[id].cwd)
                                          ? (_openBlock(), _createBlock(_component_q_item_label, {
                                              key: 0,
                                              caption: "",
                                              class: "ellipsis"
                                            }, {
                                              default: _withCtx(() => [
                                                _createTextVNode(_toDisplayString(_ctx.state.sessions[id].cwd), 1)
                                              ]),
                                              _: 2
                                            }, 1024))
                                          : _createCommentVNode("", true)
                                      ]),
                                      _: 2
                                    }, 1024)
                                  ]),
                                  _: 2
                                }, 1032, ["onClick", "data-terminal-session"])), [
                                  [_directive_close_popup]
                                ])
                              }), 128)),
                              _createVNode(_component_q_separator),
                              _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                clickable: "",
                                onClick: _ctx.openScreen
                              }, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_item_section, null, {
                                    default: _withCtx(() => [
                                      _createTextVNode(_toDisplayString(_ctx.labels.open), 1)
                                    ]),
                                    _: 1
                                  })
                                ]),
                                _: 1
                              }, 8, ["onClick"])), [
                                [_directive_close_popup]
                              ])
                            ]),
                            _: 1
                          })
                        ]),
                        _: 1
                      }, 8, ["onBeforeShow"])
                    ]),
                    _: 1
                  }, 8, ["aria-label"]))
                : _createCommentVNode("", true)
            }
        } },
        "m-terminal-copy": { hash: "6ad6f086", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, createVNode: _createVNode, createElementVNode: _createElementVNode, resolveDirective: _resolveDirective, withDirectives: _withDirectives, openBlock: _openBlock, createBlock: _createBlock } = Vue

            return function render(_ctx, _cache) {
              const _component_q_card_section = _resolveComponent("q-card-section")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_card_actions = _resolveComponent("q-card-actions")
              const _component_q_card = _resolveComponent("q-card")
              const _component_q_dialog = _resolveComponent("q-dialog")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_openBlock(), _createBlock(_component_q_dialog, {
                modelValue: _ctx.copy.open,
                "onUpdate:modelValue": $event => ((_ctx.copy.open) = $event),
                onShow: _ctx.shown
              }, {
                default: _withCtx(() => [
                  _createVNode(_component_q_card, { style: {"min-width":"360px","max-width":"90vw"} }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_card_section, { class: "text-subtitle1" }, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.labels.copyByHand), 1)
                        ]),
                        _: 1
                      }),
                      _createVNode(_component_q_card_section, { class: "q-pt-none" }, {
                        default: _withCtx(() => [
                          _createElementVNode("textarea", {
                            ref: "text",
                            readonly: "",
                            value: _ctx.copy.text,
                            rows: "8",
                            style: {"width":"100%","font-family":"monospace"}
                          }, null, 8, ["value"])
                        ]),
                        _: 1
                      }),
                      _createVNode(_component_q_card_actions, { align: "right" }, {
                        default: _withCtx(() => [
                          _withDirectives(_createVNode(_component_q_btn, {
                            flat: "",
                            "no-caps": "",
                            label: _ctx.labels.close
                          }, null, 8, ["label"]), [
                            [_directive_close_popup]
                          ])
                        ]),
                        _: 1
                      })
                    ]),
                    _: 1
                  })
                ]),
                _: 1
              }, 8, ["modelValue", "onUpdate:modelValue", "onShow"]))
            }
        } },
        "m-terminal-floats": { hash: "469de138", make: function (Vue) {
            const { renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, resolveComponent: _resolveComponent, createVNode: _createVNode, Teleport: _Teleport, createBlock: _createBlock, createCommentVNode: _createCommentVNode } = Vue

            return function render(_ctx, _cache) {
              const _component_m_terminal_view = _resolveComponent("m-terminal-view")
              const _component_m_terminal_settings = _resolveComponent("m-terminal-settings")

              return (_openBlock(), _createElementBlock(_Fragment, null, [
                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.keys, (key) => {
                  return (_openBlock(), _createElementBlock(_Fragment, { key: key }, [
                    (_ctx.target(key))
                      ? (_openBlock(), _createBlock(_Teleport, {
                          key: 0,
                          to: _ctx.target(key)
                        }, [
                          _createVNode(_component_m_terminal_view, {
                            "session-key": key,
                            "data-float-terminal": key
                          }, null, 8, ["session-key", "data-float-terminal"])
                        ], 8, ["to"]))
                      : _createCommentVNode("", true)
                  ], 64))
                }), 128)),
                _createVNode(_component_m_terminal_settings)
              ], 64))
            }
        } },
        "m-terminal-keys": { hash: "99f47568", make: function (Vue) {
            const { renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, resolveComponent: _resolveComponent, withModifiers: _withModifiers, normalizeClass: _normalizeClass, createBlock: _createBlock } = Vue

            return function render(_ctx, _cache) {
              const _component_q_btn = _resolveComponent("q-btn")

              return (_openBlock(), _createElementBlock("div", {
                class: "m-terminal-keys row no-wrap items-center",
                role: "toolbar",
                "aria-label": "Keys"
              }, [
                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.keys, (key) => {
                  return (_openBlock(), _createBlock(_component_q_btn, {
                    key: key.name,
                    dense: "",
                    flat: "",
                    "no-caps": "",
                    size: "sm",
                    class: _normalizeClass(["m-terminal-key", { 'm-terminal-key-on': _ctx.mods[key.name] }]),
                    "data-key": key.name,
                    icon: key.icon,
                    label: key.label,
                    "aria-label": key.label || key.name,
                    onMousedown: _withModifiers(() => {}, ["prevent"]),
                    onClick: $event => (_ctx.press(key.name))
                  }, null, 8, ["data-key", "icon", "label", "aria-label", "class", "onMousedown", "onClick"]))
                }), 128))
              ]))
            }
        } },
        "m-terminal-node": { hash: "e477313f", make: function (Vue) {
            const { normalizeClass: _normalizeClass, createElementVNode: _createElementVNode, toDisplayString: _toDisplayString, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, createBlock: _createBlock, createVNode: _createVNode, renderList: _renderList, Fragment: _Fragment, withModifiers: _withModifiers, normalizeStyle: _normalizeStyle } = Vue

            return function render(_ctx, _cache) {
              const _component_q_badge = _resolveComponent("q-badge")
              const _component_q_space = _resolveComponent("q-space")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_separator = _resolveComponent("q-separator")
              const _component_q_item_label = _resolveComponent("q-item-label")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_menu = _resolveComponent("q-menu")
              const _component_m_terminal_view = _resolveComponent("m-terminal-view")
              const _component_m_terminal_node = _resolveComponent("m-terminal-node")

              return (_ctx.node.pane)
                ? (_openBlock(), _createElementBlock("div", {
                    key: 0,
                    class: _normalizeClass(["m-terminal-pane column no-wrap", { 'm-terminal-pane-focused': _ctx.focused }]),
                    "data-pane": _ctx.node.id
                  }, [
                    _createElementVNode("div", {
                      class: "m-terminal-pane-header row items-center no-wrap q-px-xs",
                      onClick: $event => (_ctx.workspace.focusPane(_ctx.node.id))
                    }, [
                      _createElementVNode("span", {
                        class: _normalizeClass(["m-terminal-dot", 'm-terminal-dot-' + _ctx.dot]),
                        title: _ctx.dot
                      }, null, 10, ["title"]),
                      _createElementVNode("span", { class: "ellipsis q-ml-xs" }, _toDisplayString(_ctx.info.title || _ctx.node.session), 1),
                      (_ctx.info.cwd)
                        ? (_openBlock(), _createElementBlock("span", {
                            key: 0,
                            class: "ellipsis q-ml-sm text-caption m-terminal-muted"
                          }, _toDisplayString(_ctx.info.cwd), 1))
                        : _createCommentVNode("", true),
                      (_ctx.info.recording)
                        ? (_openBlock(), _createBlock(_component_q_badge, {
                            key: 1,
                            color: "negative",
                            class: "q-ml-sm",
                            title: _ctx.labels.recordingHint
                          }, {
                            default: _withCtx(() => [
                              _createTextVNode("REC")
                            ]),
                            _: 1
                          }, 8, ["title"]))
                        : _createCommentVNode("", true),
                      _createVNode(_component_q_space),
                      (_ctx.watchers.length || _ctx.shares.length)
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 2,
                            flat: "",
                            dense: "",
                            "no-caps": "",
                            size: "sm",
                            icon: "sym_o_visibility",
                            label: String(_ctx.watchers.length),
                            "aria-label": _ctx.labels.watchers,
                            onClick: _withModifiers(() => {}, ["stop"])
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_tooltip, null, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.labels.watchers), 1)
                                ]),
                                _: 1
                              }),
                              _createVNode(_component_q_menu, null, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_list, {
                                    dense: "",
                                    style: {"min-width":"200px"}
                                  }, {
                                    default: _withCtx(() => [
                                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.watchers, (name, at) => {
                                        return (_openBlock(), _createBlock(_component_q_item, {
                                          key: 'w' + at
                                        }, {
                                          default: _withCtx(() => [
                                            _createVNode(_component_q_item_section, null, {
                                              default: _withCtx(() => [
                                                _createTextVNode(_toDisplayString(name), 1)
                                              ]),
                                              _: 2
                                            }, 1024)
                                          ]),
                                          _: 2
                                        }, 1024))
                                      }), 128)),
                                      (_ctx.watchers.length && _ctx.shares.length)
                                        ? (_openBlock(), _createBlock(_component_q_separator, { key: 0 }))
                                        : _createCommentVNode("", true),
                                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.shares, (share) => {
                                        return (_openBlock(), _createBlock(_component_q_item, {
                                          key: share.username
                                        }, {
                                          default: _withCtx(() => [
                                            _createVNode(_component_q_item_section, null, {
                                              default: _withCtx(() => [
                                                _createTextVNode(_toDisplayString(share.username), 1),
                                                _createVNode(_component_q_item_label, { caption: "" }, {
                                                  default: _withCtx(() => [
                                                    _createTextVNode(_toDisplayString(share.write ? _ctx.labels.mayType : _ctx.labels.mayWatch), 1)
                                                  ]),
                                                  _: 2
                                                }, 1024)
                                              ]),
                                              _: 2
                                            }, 1024),
                                            _createVNode(_component_q_item_section, { side: "" }, {
                                              default: _withCtx(() => [
                                                _createVNode(_component_q_btn, {
                                                  flat: "",
                                                  dense: "",
                                                  "no-caps": "",
                                                  size: "sm",
                                                  color: "negative",
                                                  label: _ctx.labels.revoke,
                                                  onClick: $event => (_ctx.revoke(share.username))
                                                }, null, 8, ["label", "onClick"])
                                              ]),
                                              _: 2
                                            }, 1024)
                                          ]),
                                          _: 2
                                        }, 1024))
                                      }), 128))
                                    ]),
                                    _: 1
                                  })
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["label", "aria-label", "onClick"]))
                        : _createCommentVNode("", true),
                      (!_ctx.workspace.narrow)
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 3,
                            flat: "",
                            dense: "",
                            round: "",
                            size: "sm",
                            icon: "sym_o_vertical_split",
                            "aria-label": _ctx.labels.splitRight,
                            onClick: _withModifiers($event => (_ctx.workspace.splitPane(_ctx.node.id, 'row')), ["stop"])
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_tooltip, null, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.labels.splitRight), 1)
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["aria-label", "onClick"]))
                        : _createCommentVNode("", true),
                      (!_ctx.workspace.narrow)
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 4,
                            flat: "",
                            dense: "",
                            round: "",
                            size: "sm",
                            icon: "sym_o_horizontal_split",
                            "aria-label": _ctx.labels.splitDown,
                            onClick: _withModifiers($event => (_ctx.workspace.splitPane(_ctx.node.id, 'column')), ["stop"])
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_tooltip, null, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.labels.splitDown), 1)
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["aria-label", "onClick"]))
                        : _createCommentVNode("", true),
                      _createVNode(_component_q_btn, {
                        flat: "",
                        dense: "",
                        round: "",
                        size: "sm",
                        icon: _ctx.zoomed ? 'sym_o_close_fullscreen' : 'sym_o_open_in_full',
                        "aria-label": _ctx.zoomed ? _ctx.labels.unzoom : _ctx.labels.zoom,
                        onClick: _withModifiers($event => (_ctx.workspace.zoomPane(_ctx.node.id)), ["stop"])
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_tooltip, null, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.zoomed ? _ctx.labels.unzoom : _ctx.labels.zoom), 1)
                            ]),
                            _: 1
                          })
                        ]),
                        _: 1
                      }, 8, ["icon", "aria-label", "onClick"]),
                      (!_ctx.node.gone)
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 5,
                            flat: "",
                            dense: "",
                            round: "",
                            size: "sm",
                            icon: "sym_o_settings",
                            "aria-label": _ctx.labels.settings,
                            "data-pane-settings": "",
                            onClick: _withModifiers(_ctx.settings, ["stop"])
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_tooltip, null, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.labels.settings), 1)
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["aria-label", "onClick"]))
                        : _createCommentVNode("", true),
                      (_ctx.workspace.canFloat)
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 6,
                            flat: "",
                            dense: "",
                            round: "",
                            size: "sm",
                            icon: "sym_o_picture_in_picture",
                            "aria-label": _ctx.labels.float,
                            onClick: _withModifiers($event => (_ctx.workspace.floatPane(_ctx.node.id)), ["stop"])
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_tooltip, null, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.labels.float), 1)
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["aria-label", "onClick"]))
                        : _createCommentVNode("", true),
                      _createVNode(_component_q_btn, {
                        flat: "",
                        dense: "",
                        round: "",
                        size: "sm",
                        icon: "sym_o_close",
                        "aria-label": _ctx.labels.close,
                        onClick: _withModifiers($event => (_ctx.workspace.closePane(_ctx.node.id)), ["stop"])
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_tooltip, null, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.labels.close), 1)
                            ]),
                            _: 1
                          })
                        ]),
                        _: 1
                      }, 8, ["aria-label", "onClick"]),
                      _createVNode(_component_q_btn, {
                        flat: "",
                        dense: "",
                        round: "",
                        size: "sm",
                        icon: "sym_o_power_settings_new",
                        "aria-label": _ctx.labels.end,
                        onClick: _withModifiers($event => (_ctx.workspace.endPane(_ctx.node.id)), ["stop"])
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_tooltip, null, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.labels.end), 1)
                            ]),
                            _: 1
                          })
                        ]),
                        _: 1
                      }, 8, ["aria-label", "onClick"])
                    ], 8, ["onClick"]),
                    (_ctx.node.gone)
                      ? (_openBlock(), _createElementBlock("div", {
                          key: 0,
                          class: "col column flex-center q-pa-md text-center m-terminal-muted"
                        }, [
                          _createElementVNode("div", null, _toDisplayString(_ctx.labels.gone), 1),
                          _createVNode(_component_q_btn, {
                            unelevated: "",
                            "no-caps": "",
                            color: "primary",
                            class: "q-mt-sm",
                            label: _ctx.labels.startAgain,
                            onClick: $event => (_ctx.workspace.startAgain(_ctx.node.id))
                          }, null, 8, ["label", "onClick"])
                        ]))
                      : (_ctx.floating)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 1,
                            class: "col column flex-center q-pa-md text-center m-terminal-muted"
                          }, [
                            _createElementVNode("div", null, _toDisplayString(_ctx.labels.floating), 1),
                            _createVNode(_component_q_btn, {
                              unelevated: "",
                              "no-caps": "",
                              color: "primary",
                              class: "q-mt-sm",
                              label: _ctx.labels.showHere,
                              onClick: $event => (_ctx.workspace.showHere(_ctx.node.session))
                            }, null, 8, ["label", "onClick"])
                          ]))
                        : (_openBlock(), _createBlock(_component_m_terminal_view, {
                            key: 2,
                            class: "col",
                            style: {"min-height":"0"},
                            "session-key": _ctx.node.session,
                            onFocused: $event => (_ctx.workspace.focusPane(_ctx.node.id))
                          }, null, 8, ["session-key", "onFocused"]))
                  ], 10, ["data-pane"]))
                : (_openBlock(), _createElementBlock("div", {
                    key: 1,
                    class: _normalizeClass(["m-terminal-split no-wrap", _ctx.node.dir === 'row' ? 'row' : 'column'])
                  }, [
                    _createVNode(_component_m_terminal_node, {
                      node: _ctx.node.a,
                      style: _normalizeStyle([{ flex: _ctx.node.ratio + ' 1 0' }, {"min-width":"0","min-height":"0"}])
                    }, null, 8, ["node", "style"]),
                    _createElementVNode("div", {
                      class: _normalizeClass(["m-terminal-divider", _ctx.node.dir === 'row' ? 'm-terminal-divider-row' : 'm-terminal-divider-column']),
                      onPointerdown: _ctx.startDrag
                    }, null, 42, ["onPointerdown"]),
                    _createVNode(_component_m_terminal_node, {
                      node: _ctx.node.b,
                      style: _normalizeStyle([{ flex: (1 - _ctx.node.ratio) + ' 1 0' }, {"min-width":"0","min-height":"0"}])
                    }, null, 8, ["node", "style"])
                  ], 2))
            }
        } },
        "m-terminal-player": { hash: "8cbbbbb3", make: function (Vue) {
            const { toDisplayString: _toDisplayString, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, createElementVNode: _createElementVNode, resolveComponent: _resolveComponent, createVNode: _createVNode } = Vue

            return function render(_ctx, _cache) {
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_slider = _resolveComponent("q-slider")
              const _component_q_btn_toggle = _resolveComponent("q-btn-toggle")

              return (_openBlock(), _createElementBlock("div", { class: "column no-wrap q-gutter-y-xs m-terminal-player" }, [
                (_ctx.failed)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 0,
                      class: "text-negative"
                    }, _toDisplayString(_ctx.failed), 1))
                  : _createCommentVNode("", true),
                _createElementVNode("div", {
                  ref: "screen",
                  class: "m-terminal-player-screen",
                  style: {"overflow":"auto"}
                }, null, 512),
                (_ctx.loaded)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 1,
                      class: "row items-center no-wrap q-gutter-x-sm"
                    }, [
                      _createVNode(_component_q_btn, {
                        dense: "",
                        flat: "",
                        round: "",
                        icon: _ctx.playing ? 'sym_o_pause' : 'sym_o_play_arrow',
                        "aria-label": _ctx.playing ? _ctx.labels.pause : _ctx.labels.play,
                        onClick: $event => (_ctx.playing ? _ctx.stop() : _ctx.play())
                      }, null, 8, ["icon", "aria-label", "onClick"]),
                      _createVNode(_component_q_slider, {
                        class: "col",
                        dense: "",
                        min: 0,
                        max: _ctx.duration || 1,
                        step: 0.1,
                        "model-value": _ctx.at,
                        "onUpdate:modelValue": _ctx.seek
                      }, null, 8, ["max", "model-value", "onUpdate:modelValue"]),
                      _createVNode(_component_q_btn_toggle, {
                        dense: "",
                        flat: "",
                        "no-caps": "",
                        size: "sm",
                        "model-value": _ctx.speed,
                        "onUpdate:modelValue": _ctx.setSpeed,
                        options: [{label: '1×', value: 1}, {label: '2×', value: 2}, {label: '4×', value: 4}]
                      }, null, 8, ["model-value", "onUpdate:modelValue"]),
                      _createVNode(_component_q_btn, {
                        dense: "",
                        flat: "",
                        "no-caps": "",
                        size: "sm",
                        icon: "sym_o_download",
                        label: _ctx.labels.download,
                        href: _ctx.downloadUrl,
                        target: "_blank"
                      }, null, 8, ["label", "href"])
                    ]))
                  : _createCommentVNode("", true)
              ]))
            }
        } },
        "m-terminal-settings": { hash: "a0c2b6ae", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, createVNode: _createVNode, createElementVNode: _createElementVNode, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, renderList: _renderList, Fragment: _Fragment, createElementBlock: _createElementBlock, resolveDirective: _resolveDirective, withDirectives: _withDirectives } = Vue

            return function render(_ctx, _cache) {
              const _component_q_card_section = _resolveComponent("q-card-section")
              const _component_q_select = _resolveComponent("q-select")
              const _component_q_toggle = _resolveComponent("q-toggle")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_input = _resolveComponent("q-input")
              const _component_q_space = _resolveComponent("q-space")
              const _component_q_card_actions = _resolveComponent("q-card-actions")
              const _component_q_card = _resolveComponent("q-card")
              const _component_q_dialog = _resolveComponent("q-dialog")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_openBlock(), _createBlock(_component_q_dialog, {
                modelValue: _ctx.state.settingsOpen,
                "onUpdate:modelValue": $event => ((_ctx.state.settingsOpen) = $event),
                "aria-labelledby": "TerminalSettingsTitle"
              }, {
                default: _withCtx(() => [
                  _createVNode(_component_q_card, {
                    style: {"min-width":"320px","max-width":"92vw"},
                    id: "TerminalSettings"
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_card_section, {
                        class: "text-h6",
                        id: "TerminalSettingsTitle"
                      }, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.labels.settings), 1)
                        ]),
                        _: 1
                      }),
                      (_ctx.own || _ctx.keepsScrollback)
                        ? (_openBlock(), _createBlock(_component_q_card_section, {
                            key: 0,
                            class: "q-pt-none q-gutter-sm",
                            id: "TerminalThisSession"
                          }, {
                            default: _withCtx(() => [
                              _createElementVNode("div", null, [
                                _createElementVNode("div", { class: "text-subtitle2 ellipsis" }, _toDisplayString(_ctx.labels.thisSession) + ": " + _toDisplayString(_ctx.info.title || _ctx.state.settingsKey), 1),
                                _createElementVNode("div", { class: "text-caption m-terminal-muted" }, _toDisplayString(_ctx.labels.sessionHint), 1)
                              ]),
                              (_ctx.own)
                                ? (_openBlock(), _createBlock(_component_q_select, {
                                    key: 0,
                                    dense: "",
                                    outlined: "",
                                    "emit-value": "",
                                    "map-options": "",
                                    "model-value": _ctx.info.notify || 'default',
                                    options: _ctx.notifyChoices,
                                    label: _ctx.labels.sessionNotify,
                                    "onUpdate:modelValue": _ctx.setNotify
                                  }, null, 8, ["model-value", "options", "label", "onUpdate:modelValue"]))
                                : _createCommentVNode("", true),
                              (_ctx.mayRecord)
                                ? (_openBlock(), _createBlock(_component_q_toggle, {
                                    key: 1,
                                    "model-value": !!_ctx.info.recording,
                                    label: _ctx.labels.record,
                                    "onUpdate:modelValue": _ctx.setRecording
                                  }, null, 8, ["model-value", "label", "onUpdate:modelValue"]))
                                : _createCommentVNode("", true),
                              (_ctx.keepsScrollback)
                                ? (_openBlock(), _createBlock(_component_q_btn, {
                                    key: 2,
                                    outline: "",
                                    "no-caps": "",
                                    size: "sm",
                                    icon: "sym_o_clear_all",
                                    label: _ctx.labels.clear,
                                    id: "TerminalClearScrollback",
                                    onClick: _ctx.clearScrollback
                                  }, null, 8, ["label", "onClick"]))
                                : _createCommentVNode("", true)
                            ]),
                            _: 1
                          }))
                        : _createCommentVNode("", true),
                      _createVNode(_component_q_card_section, { class: "q-pt-none q-gutter-sm" }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_input, {
                            dense: "",
                            outlined: "",
                            type: "number",
                            modelValue: _ctx.draft.fontSize,
                            "onUpdate:modelValue": $event => ((_ctx.draft.fontSize) = $event),
                            modelModifiers: { number: true },
                            label: _ctx.labels.fontSize,
                            min: 8,
                            max: 32
                          }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                          _createVNode(_component_q_select, {
                            dense: "",
                            outlined: "",
                            "emit-value": "",
                            "map-options": "",
                            modelValue: _ctx.draft.palette,
                            "onUpdate:modelValue": $event => ((_ctx.draft.palette) = $event),
                            options: _ctx.paletteChoices,
                            label: _ctx.labels.palette
                          }, null, 8, ["modelValue", "onUpdate:modelValue", "options", "label"]),
                          _createVNode(_component_q_select, {
                            dense: "",
                            outlined: "",
                            modelValue: _ctx.draft.fontFamily,
                            "onUpdate:modelValue": $event => ((_ctx.draft.fontFamily) = $event),
                            options: _ctx.fontChoices,
                            label: _ctx.labels.fontFamily,
                            hint: _ctx.labels.fontFamilyHint,
                            "use-input": "",
                            "fill-input": "",
                            "hide-selected": "",
                            "input-debounce": "0",
                            "new-value-mode": "add",
                            onInputValue: (value) => _ctx.draft.fontFamily = value
                          }, null, 8, ["modelValue", "onUpdate:modelValue", "options", "label", "hint", "onInputValue"]),
                          _createVNode(_component_q_input, {
                            dense: "",
                            outlined: "",
                            type: "number",
                            modelValue: _ctx.draft.scrollback,
                            "onUpdate:modelValue": $event => ((_ctx.draft.scrollback) = $event),
                            modelModifiers: { number: true },
                            label: _ctx.labels.scrollback,
                            min: 0,
                            max: 100000
                          }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                          _createVNode(_component_q_select, {
                            dense: "",
                            outlined: "",
                            "emit-value": "",
                            "map-options": "",
                            modelValue: _ctx.draft.opensFirst,
                            "onUpdate:modelValue": $event => ((_ctx.draft.opensFirst) = $event),
                            options: _ctx.firstChoices,
                            label: _ctx.labels.opensFirst
                          }, null, 8, ["modelValue", "onUpdate:modelValue", "options", "label"]),
                          _createVNode(_component_q_select, {
                            dense: "",
                            outlined: "",
                            "emit-value": "",
                            "map-options": "",
                            modelValue: _ctx.draft.bell,
                            "onUpdate:modelValue": $event => ((_ctx.draft.bell) = $event),
                            options: _ctx.bellChoices,
                            label: _ctx.labels.bell
                          }, null, 8, ["modelValue", "onUpdate:modelValue", "options", "label"]),
                          _createVNode(_component_q_toggle, {
                            modelValue: _ctx.draft.keepOnClear,
                            "onUpdate:modelValue": $event => ((_ctx.draft.keepOnClear) = $event),
                            label: _ctx.labels.keepOnClear
                          }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                          _createVNode(_component_q_toggle, {
                            modelValue: _ctx.draft.copyOnSelect,
                            "onUpdate:modelValue": $event => ((_ctx.draft.copyOnSelect) = $event),
                            label: _ctx.labels.copyOnSelect
                          }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                          _createVNode(_component_q_toggle, {
                            modelValue: _ctx.draft.pasteProtection,
                            "onUpdate:modelValue": $event => ((_ctx.draft.pasteProtection) = $event),
                            label: _ctx.labels.pasteProtection
                          }, null, 8, ["modelValue", "onUpdate:modelValue", "label"])
                        ]),
                        _: 1
                      }),
                      _createVNode(_component_q_card_section, {
                        class: "q-pt-none",
                        id: "TerminalNotify"
                      }, {
                        default: _withCtx(() => [
                          _createElementVNode("div", { class: "text-subtitle2" }, _toDisplayString(_ctx.labels.notifications), 1),
                          _createElementVNode("div", { class: "text-caption m-terminal-muted" }, _toDisplayString(_ctx.labels.notificationsHint), 1),
                          _createVNode(_component_q_toggle, {
                            modelValue: _ctx.draft.notifyBlocked,
                            "onUpdate:modelValue": $event => ((_ctx.draft.notifyBlocked) = $event),
                            label: _ctx.labels.notifyBlocked
                          }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                          _createVNode(_component_q_toggle, {
                            modelValue: _ctx.draft.notifyDone,
                            "onUpdate:modelValue": $event => ((_ctx.draft.notifyDone) = $event),
                            label: _ctx.labels.notifyDone
                          }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                          _createVNode(_component_q_toggle, {
                            modelValue: _ctx.draft.notifyBell,
                            "onUpdate:modelValue": $event => ((_ctx.draft.notifyBell) = $event),
                            label: _ctx.labels.notifyBell
                          }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                          _createVNode(_component_q_input, {
                            dense: "",
                            outlined: "",
                            type: "number",
                            modelValue: _ctx.draft.notifyLongCommandSeconds,
                            "onUpdate:modelValue": $event => ((_ctx.draft.notifyLongCommandSeconds) = $event),
                            modelModifiers: { number: true },
                            min: 0,
                            label: _ctx.labels.notifyLong,
                            hint: _ctx.labels.notifyLongHint
                          }, null, 8, ["modelValue", "onUpdate:modelValue", "label", "hint"])
                        ]),
                        _: 1
                      }),
                      (_ctx.canHost)
                        ? (_openBlock(), _createBlock(_component_q_card_section, {
                            key: 1,
                            class: "q-pt-none",
                            id: "TerminalProfiles"
                          }, {
                            default: _withCtx(() => [
                              _createElementVNode("div", { class: "text-subtitle2" }, _toDisplayString(_ctx.labels.profiles), 1),
                              _createElementVNode("div", { class: "text-caption m-terminal-muted q-mb-sm" }, _toDisplayString(_ctx.labels.profilesHint), 1),
                              (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.profileDraft, (profile, index) => {
                                return (_openBlock(), _createElementBlock("div", {
                                  key: index,
                                  class: "row q-col-gutter-xs items-center q-mb-xs"
                                }, [
                                  _createVNode(_component_q_input, {
                                    dense: "",
                                    outlined: "",
                                    class: "col-3",
                                    modelValue: profile.name,
                                    "onUpdate:modelValue": $event => ((profile.name) = $event),
                                    label: _ctx.labels.profileName
                                  }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                                  _createVNode(_component_q_input, {
                                    dense: "",
                                    outlined: "",
                                    class: "col-3",
                                    modelValue: profile.command,
                                    "onUpdate:modelValue": $event => ((profile.command) = $event),
                                    label: _ctx.labels.profileCommand
                                  }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                                  _createVNode(_component_q_input, {
                                    dense: "",
                                    outlined: "",
                                    class: "col",
                                    modelValue: profile.args,
                                    "onUpdate:modelValue": $event => ((profile.args) = $event),
                                    label: _ctx.labels.profileArgs
                                  }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                                  _createVNode(_component_q_input, {
                                    dense: "",
                                    outlined: "",
                                    class: "col-12",
                                    modelValue: profile.directory,
                                    "onUpdate:modelValue": $event => ((profile.directory) = $event),
                                    label: _ctx.labels.profileDirectory
                                  }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                                  _createVNode(_component_q_toggle, {
                                    dense: "",
                                    modelValue: profile.agent,
                                    "onUpdate:modelValue": $event => ((profile.agent) = $event),
                                    label: _ctx.labels.profileAgent
                                  }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                                  _createVNode(_component_q_space),
                                  _createVNode(_component_q_btn, {
                                    flat: "",
                                    dense: "",
                                    round: "",
                                    size: "sm",
                                    icon: "sym_o_delete",
                                    "aria-label": _ctx.labels.remove,
                                    onClick: $event => (_ctx.profileDraft.splice(index, 1))
                                  }, null, 8, ["aria-label", "onClick"])
                                ]))
                              }), 128)),
                              _createVNode(_component_q_btn, {
                                flat: "",
                                dense: "",
                                "no-caps": "",
                                icon: "sym_o_add",
                                label: _ctx.labels.addProfile,
                                onClick: $event => (_ctx.profileDraft.push({ name: '', command: '', args: '', directory: '', agent: false }))
                              }, null, 8, ["label", "onClick"])
                            ]),
                            _: 1
                          }))
                        : _createCommentVNode("", true),
                      _createVNode(_component_q_card_actions, { align: "right" }, {
                        default: _withCtx(() => [
                          _withDirectives(_createVNode(_component_q_btn, {
                            flat: "",
                            "no-caps": "",
                            label: _ctx.labels.cancel
                          }, null, 8, ["label"]), [
                            [_directive_close_popup]
                          ]),
                          _withDirectives(_createVNode(_component_q_btn, {
                            unelevated: "",
                            "no-caps": "",
                            color: "primary",
                            label: _ctx.labels.save,
                            id: "TerminalSettingsSave",
                            onClick: _ctx.save
                          }, null, 8, ["label", "onClick"]), [
                            [_directive_close_popup]
                          ])
                        ]),
                        _: 1
                      })
                    ]),
                    _: 1
                  })
                ]),
                _: 1
              }, 8, ["modelValue", "onUpdate:modelValue"]))
            }
        } },
        "m-terminal-view": { hash: "2ebae70f", make: function (Vue) {
            const { resolveComponent: _resolveComponent, withModifiers: _withModifiers, withKeys: _withKeys, createVNode: _createVNode, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, createElementVNode: _createElementVNode, createBlock: _createBlock, toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, withCtx: _withCtx } = Vue

            return function render(_ctx, _cache) {
              const _component_q_input = _resolveComponent("q-input")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_menu = _resolveComponent("q-menu")
              const _component_q_spinner = _resolveComponent("q-spinner")
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_m_terminal_keys = _resolveComponent("m-terminal-keys")

              return (_openBlock(), _createElementBlock("div", {
                class: "m-terminal-view column no-wrap fit",
                onFocusin: $event => (_ctx.$emit('focused'))
              }, [
                (_ctx.shown.searching)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 0,
                      class: "m-terminal-search row items-center no-wrap q-px-xs q-gutter-xs"
                    }, [
                      _createVNode(_component_q_input, {
                        ref: "search",
                        dense: "",
                        borderless: "",
                        modelValue: _ctx.query,
                        "onUpdate:modelValue": [$event => ((_ctx.query) = $event), $event => (_ctx.find(false))],
                        placeholder: _ctx.labels.find,
                        class: "col",
                        error: !_ctx.found,
                        "hide-bottom-space": "",
                        onKeydown: [
                          _withKeys(_withModifiers($event => (_ctx.find($event.shiftKey)), ["prevent"]), ["enter"]),
                          _withKeys(_withModifiers(_ctx.closeSearch, ["prevent","stop"]), ["esc"])
                        ]
                      }, null, 8, ["modelValue", "onUpdate:modelValue", "placeholder", "error", "onKeydown"]),
                      _createVNode(_component_q_btn, {
                        flat: "",
                        dense: "",
                        round: "",
                        size: "sm",
                        icon: "sym_o_keyboard_arrow_up",
                        "aria-label": _ctx.labels.previous,
                        onClick: $event => (_ctx.find(true))
                      }, null, 8, ["aria-label", "onClick"]),
                      _createVNode(_component_q_btn, {
                        flat: "",
                        dense: "",
                        round: "",
                        size: "sm",
                        icon: "sym_o_keyboard_arrow_down",
                        "aria-label": _ctx.labels.next,
                        onClick: $event => (_ctx.find(false))
                      }, null, 8, ["aria-label", "onClick"]),
                      _createVNode(_component_q_btn, {
                        flat: "",
                        dense: "",
                        round: "",
                        size: "sm",
                        icon: "sym_o_close",
                        "aria-label": _ctx.labels.close,
                        onClick: _ctx.closeSearch
                      }, null, 8, ["aria-label", "onClick"])
                    ]))
                  : _createCommentVNode("", true),
                _createElementVNode("div", {
                  class: "col relative-position",
                  style: {"min-height":"0"}
                }, [
                  _createElementVNode("div", {
                    ref: "screen",
                    class: "m-terminal-host absolute-full overflow-hidden",
                    onClick: _ctx.focus
                  }, null, 8, ["onClick"]),
                  (_ctx.shown.away)
                    ? (_openBlock(), _createBlock(_component_q_btn, {
                        key: 0,
                        unelevated: "",
                        dense: "",
                        "no-caps": "",
                        size: "sm",
                        color: "primary",
                        icon: "sym_o_vertical_align_bottom",
                        class: "m-terminal-end",
                        label: _ctx.labels.toEnd,
                        onMousedown: _withModifiers(() => {}, ["prevent"]),
                        onClick: _ctx.toEnd
                      }, null, 8, ["label", "onMousedown", "onClick"]))
                    : _createCommentVNode("", true)
                ]),
                _createVNode(_component_q_menu, {
                  ref: "menu",
                  "no-parent-event": "",
                  "touch-position": "",
                  "auto-close": ""
                }, {
                  default: _withCtx(() => [
                    _createVNode(_component_q_list, {
                      dense: "",
                      style: {"min-width":"160px"}
                    }, {
                      default: _withCtx(() => [
                        _createVNode(_component_q_item, {
                          clickable: "",
                          onClick: $event => (_ctx.menu('copy'))
                        }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_item_section, null, {
                              default: _withCtx(() => [
                                _createTextVNode(_toDisplayString(_ctx.labels.copy), 1)
                              ]),
                              _: 1
                            }),
                            _createVNode(_component_q_item_section, {
                              side: "",
                              class: "text-caption"
                            }, {
                              default: _withCtx(() => [
                                _createTextVNode("Ctrl+Shift+C")
                              ]),
                              _: 1
                            })
                          ]),
                          _: 1
                        }, 8, ["onClick"]),
                        _createVNode(_component_q_item, {
                          clickable: "",
                          onClick: $event => (_ctx.menu('paste'))
                        }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_item_section, null, {
                              default: _withCtx(() => [
                                _createTextVNode(_toDisplayString(_ctx.labels.paste), 1)
                              ]),
                              _: 1
                            }),
                            _createVNode(_component_q_item_section, {
                              side: "",
                              class: "text-caption"
                            }, {
                              default: _withCtx(() => [
                                _createTextVNode("Ctrl+Shift+V")
                              ]),
                              _: 1
                            })
                          ]),
                          _: 1
                        }, 8, ["onClick"]),
                        _createVNode(_component_q_item, {
                          clickable: "",
                          onClick: $event => (_ctx.menu('selectAll'))
                        }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_item_section, null, {
                              default: _withCtx(() => [
                                _createTextVNode(_toDisplayString(_ctx.labels.selectAll), 1)
                              ]),
                              _: 1
                            })
                          ]),
                          _: 1
                        }, 8, ["onClick"]),
                        _createVNode(_component_q_item, {
                          clickable: "",
                          onClick: $event => (_ctx.menu('find'))
                        }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_item_section, null, {
                              default: _withCtx(() => [
                                _createTextVNode(_toDisplayString(_ctx.labels.find), 1)
                              ]),
                              _: 1
                            }),
                            _createVNode(_component_q_item_section, {
                              side: "",
                              class: "text-caption"
                            }, {
                              default: _withCtx(() => [
                                _createTextVNode("Ctrl+Shift+F")
                              ]),
                              _: 1
                            })
                          ]),
                          _: 1
                        }, 8, ["onClick"]),
                        _createVNode(_component_q_item, {
                          clickable: "",
                          onClick: $event => (_ctx.menu('clear'))
                        }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_item_section, null, {
                              default: _withCtx(() => [
                                _createTextVNode(_toDisplayString(_ctx.labels.clear), 1)
                              ]),
                              _: 1
                            })
                          ]),
                          _: 1
                        }, 8, ["onClick"])
                      ]),
                      _: 1
                    })
                  ]),
                  _: 1
                }, 512),
                (_ctx.shown.reconnecting)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 1,
                      class: "m-terminal-closed row items-center no-wrap q-pa-xs q-gutter-sm text-caption"
                    }, [
                      _createVNode(_component_q_spinner, { size: "1em" }),
                      _createElementVNode("span", null, _toDisplayString(_ctx.labels.reconnecting), 1)
                    ]))
                  : (_ctx.shown.closed)
                    ? (_openBlock(), _createElementBlock("div", {
                        key: 2,
                        class: "m-terminal-closed row items-center no-wrap q-pa-sm q-gutter-sm",
                        id: "TerminalClosed"
                      }, [
                        _createVNode(_component_q_icon, { name: "sym_o_link_off" }),
                        _createElementVNode("span", { class: "col" }, _toDisplayString(_ctx.shown.reason), 1),
                        _createVNode(_component_q_btn, {
                          dense: "",
                          unelevated: "",
                          "no-caps": "",
                          color: "primary",
                          label: _ctx.shown.taken ? _ctx.labels.takeBack : _ctx.shown.reauth ? _ctx.labels.confirm : _ctx.labels.reconnect,
                          onClick: _ctx.reconnect
                        }, null, 8, ["label", "onClick"])
                      ]))
                    : (_ctx.shown.failed)
                      ? (_openBlock(), _createElementBlock("div", {
                          key: 3,
                          class: "m-terminal-closed q-pa-sm text-negative"
                        }, _toDisplayString(_ctx.shown.failed), 1))
                      : (_ctx.shown.watching)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 4,
                            class: "m-terminal-closed row items-center no-wrap q-pa-xs q-gutter-sm text-caption",
                            id: "TerminalWatching"
                          }, [
                            _createVNode(_component_q_icon, { name: "sym_o_visibility" }),
                            _createElementVNode("span", { class: "col" }, _toDisplayString(_ctx.watchingText), 1),
                            (_ctx.mayType)
                              ? (_openBlock(), _createBlock(_component_q_btn, {
                                  key: 0,
                                  dense: "",
                                  flat: "",
                                  "no-caps": "",
                                  color: "primary",
                                  label: _ctx.labels.takeBack,
                                  onClick: _ctx.takeBack
                                }, null, 8, ["label", "onClick"]))
                              : _createCommentVNode("", true)
                          ]))
                        : _createCommentVNode("", true),
                (_ctx.touch)
                  ? (_openBlock(), _createBlock(_component_m_terminal_keys, {
                      key: 5,
                      "session-key": _ctx.sessionKey
                    }, null, 8, ["session-key"]))
                  : _createCommentVNode("", true)
              ], 40, ["onFocusin"]))
            }
        } },
        "m-text-area": { hash: "e1e07009", make: function (Vue) {
            const { resolveComponent: _resolveComponent, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, toDisplayString: _toDisplayString, createElementBlock: _createElementBlock, createVNode: _createVNode, createElementVNode: _createElementVNode, createTextVNode: _createTextVNode, withCtx: _withCtx, mergeProps: _mergeProps } = Vue

            return function render(_ctx, _cache) {
              const _component_m_rich_text = _resolveComponent("m-rich-text")
              const _component_m_code_editor = _resolveComponent("m-code-editor")
              const _component_q_editor = _resolveComponent("q-editor")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_input = _resolveComponent("q-input")

              return (_ctx.editorType === 'rich' || _ctx.editorType === 'rich-light')
                ? (_openBlock(), _createBlock(_component_m_rich_text, {
                    key: 0,
                    light: _ctx.editorType === 'rich-light',
                    "model-value": _ctx.local,
                    "onUpdate:modelValue": _ctx.onInput,
                    name: _ctx.name,
                    id: _ctx.id,
                    label: _ctx.label,
                    form: _ctx.form,
                    disable: _ctx.disable,
                    readonly: _ctx.readonly,
                    tooltip: _ctx.tooltip,
                    rows: _ctx.rows,
                    "mention-url": _ctx.mentionUrl,
                    "mention-parameters": _ctx.mentionParameters,
                    "record-url": _ctx.recordUrl,
                    "record-parameters": _ctx.recordParameters
                  }, null, 8, ["light", "model-value", "onUpdate:modelValue", "name", "id", "label", "form", "disable", "readonly", "tooltip", "rows", "mention-url", "mention-parameters", "record-url", "record-parameters"]))
                : (_ctx.editorType === 'code' && _ctx.codeReady)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 1,
                      class: "m-text-area-editor"
                    }, [
                      (_ctx.label)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 0,
                            class: "text-caption text-grey-7"
                          }, _toDisplayString(_ctx.label), 1))
                        : _createCommentVNode("", true),
                      _createVNode(_component_m_code_editor, {
                        "model-value": _ctx.local,
                        "onUpdate:modelValue": _ctx.onInput,
                        language: _ctx.language,
                        "read-only": _ctx.readonly || _ctx.disable,
                        name: _ctx.name,
                        form: _ctx.form,
                        "aria-label": _ctx.label || undefined,
                        "min-height": "8rem",
                        "max-height": "32rem"
                      }, null, 8, ["model-value", "onUpdate:modelValue", "language", "read-only", "name", "form", "aria-label"])
                    ]))
                  : (_ctx.editorType === 'html')
                    ? (_openBlock(), _createElementBlock("div", {
                        key: 2,
                        class: "m-text-area-editor"
                      }, [
                        (_ctx.label)
                          ? (_openBlock(), _createElementBlock("div", {
                              key: 0,
                              class: "text-caption text-grey-7"
                            }, _toDisplayString(_ctx.label), 1))
                          : _createCommentVNode("", true),
                        _createVNode(_component_q_editor, {
                          "model-value": _ctx.local,
                          "onUpdate:modelValue": _ctx.onInput,
                          toolbar: _ctx.toolbar,
                          dense: "",
                          "min-height": "12rem",
                          readonly: _ctx.readonly,
                          disable: _ctx.disable
                        }, null, 8, ["model-value", "onUpdate:modelValue", "toolbar", "readonly", "disable"]),
                        _createElementVNode("input", {
                          type: "hidden",
                          name: _ctx.name,
                          value: _ctx.local,
                          form: _ctx.form
                        }, null, 8, ["name", "value", "form"])
                      ]))
                    : (_ctx.editorType === 'md')
                      ? (_openBlock(), _createElementBlock("div", {
                          key: 3,
                          class: "m-text-area-editor"
                        }, [
                          _createVNode(_component_q_input, _mergeProps({
                            type: "textarea",
                            dense: "",
                            outlined: "",
                            "stack-label": "",
                            "hide-bottom-space": "",
                            label: _ctx.label,
                            "model-value": _ctx.local,
                            "onUpdate:modelValue": _ctx.onInput,
                            name: _ctx.name,
                            for: _ctx.id,
                            rows: _ctx.rows,
                            readonly: _ctx.readonly,
                            disable: _ctx.disable,
                            form: _ctx.form,
                            "bg-color": _ctx.bg,
                            autogrow: ""
                          }, _ctx.errorAttrs), {
                            after: _withCtx(() => [
                              _createVNode(_component_q_btn, {
                                flat: "",
                                round: "",
                                dense: "",
                                size: "sm",
                                icon: _ctx.preview ? 'edit' : 'visibility',
                                "aria-label": _ctx.preview ? 'Edit' : 'Preview',
                                "aria-pressed": _ctx.preview ? 'true' : 'false',
                                onClick: _ctx.togglePreview
                              }, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_tooltip, null, {
                                    default: _withCtx(() => [
                                      _createTextVNode(_toDisplayString(_ctx.preview ? 'Edit' : 'Preview'), 1)
                                    ]),
                                    _: 1
                                  })
                                ]),
                                _: 1
                              }, 8, ["icon", "aria-label", "aria-pressed", "onClick"])
                            ]),
                            _: 1
                          }, 16, ["label", "model-value", "onUpdate:modelValue", "name", "for", "rows", "readonly", "disable", "form", "bg-color"]),
                          (_ctx.preview)
                            ? (_openBlock(), _createElementBlock("div", {
                                key: 0,
                                class: "q-pa-sm markdown-preview",
                                innerHTML: _ctx.previewHtml
                              }, null, 8, ["innerHTML"]))
                            : _createCommentVNode("", true)
                        ]))
                      : (_openBlock(), _createBlock(_component_q_input, _mergeProps({
                          key: 4,
                          type: "textarea",
                          dense: "",
                          outlined: "",
                          "stack-label": "",
                          "hide-bottom-space": "",
                          "no-error-icon": "",
                          label: _ctx.label,
                          "model-value": _ctx.local,
                          "onUpdate:modelValue": _ctx.onInput,
                          name: _ctx.name,
                          for: _ctx.id,
                          rows: _ctx.rows,
                          cols: _ctx.cols,
                          readonly: _ctx.readonly,
                          autogrow: _ctx.autogrow,
                          maxlength: _ctx.maxlength,
                          disable: _ctx.disable,
                          form: _ctx.form,
                          "bg-color": _ctx.bg
                        }, _ctx.errorAttrs), {
                          default: _withCtx(() => [
                            (_ctx.tooltip)
                              ? (_openBlock(), _createBlock(_component_q_tooltip, { key: 0 }, {
                                  default: _withCtx(() => [
                                    _createTextVNode(_toDisplayString(_ctx.tooltip), 1)
                                  ]),
                                  _: 1
                                }))
                              : _createCommentVNode("", true)
                          ]),
                          _: 1
                        }, 16, ["label", "model-value", "onUpdate:modelValue", "name", "for", "rows", "cols", "readonly", "autogrow", "maxlength", "disable", "form", "bg-color"]))
            }
        } },
        "m-text-find": { hash: "852d4cb7", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, createVNode: _createVNode, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, createElementVNode: _createElementVNode, createSlots: _createSlots } = Vue

            return function render(_ctx, _cache) {
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_select = _resolveComponent("q-select")
              const _component_q_toggle = _resolveComponent("q-toggle")
              const _component_q_menu = _resolveComponent("q-menu")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_m_text_line = _resolveComponent("m-text-line")

              return (_openBlock(), _createBlock(_component_m_text_line, {
                label: _ctx.label,
                name: _ctx.name,
                id: _ctx.id,
                size: _ctx.size,
                maxlength: _ctx.maxlength,
                form: _ctx.form,
                tooltip: _ctx.tooltip,
                modelValue: _ctx.fields[_ctx.name],
                "onUpdate:modelValue": $event => ((_ctx.fields[_ctx.name]) = $event)
              }, _createSlots({ _: 2 }, [
                (_ctx.hideOptions !== 'true')
                  ? {
                      name: "append",
                      fn: _withCtx(() => [
                        _createVNode(_component_q_btn, {
                          flat: "",
                          round: "",
                          dense: "",
                          size: "sm",
                          icon: "tune",
                          "aria-label": _ctx.optionsLabel,
                          color: _ctx.optionsActive ? 'primary' : 'grey-6'
                        }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_tooltip, null, {
                              default: _withCtx(() => [
                                _createTextVNode(_toDisplayString(_ctx.optionsLabel), 1)
                              ]),
                              _: 1
                            }),
                            _createVNode(_component_q_menu, { class: "m-text-find-options q-pa-sm" }, {
                              default: _withCtx(() => [
                                _createElementVNode("div", { class: "column q-gutter-y-xs" }, [
                                  (_ctx.hideOptions !== 'operator')
                                    ? (_openBlock(), _createBlock(_component_q_select, {
                                        key: 0,
                                        dense: "",
                                        outlined: "",
                                        "options-dense": "",
                                        "emit-value": "",
                                        "map-options": "",
                                        "stack-label": "",
                                        "hide-bottom-space": "",
                                        label: "Operator",
                                        name: _ctx.name + '_op',
                                        modelValue: _ctx.fields[_ctx.name + '_op'],
                                        "onUpdate:modelValue": $event => ((_ctx.fields[_ctx.name + '_op']) = $event),
                                        options: _ctx.operators,
                                        form: _ctx.form,
                                        behavior: "menu"
                                      }, null, 8, ["name", "modelValue", "onUpdate:modelValue", "options", "form"]))
                                    : _createCommentVNode("", true),
                                  (_ctx.hideOptions !== 'operator')
                                    ? (_openBlock(), _createBlock(_component_q_toggle, {
                                        key: 1,
                                        dense: "",
                                        size: "sm",
                                        name: _ctx.name + '_not',
                                        label: "Not",
                                        "true-value": "Y",
                                        "false-value": "N",
                                        modelValue: _ctx.fields[_ctx.name + '_not'],
                                        "onUpdate:modelValue": $event => ((_ctx.fields[_ctx.name + '_not']) = $event),
                                        form: _ctx.form
                                      }, null, 8, ["name", "modelValue", "onUpdate:modelValue", "form"]))
                                    : _createCommentVNode("", true),
                                  (_ctx.hideOptions !== 'ignore-case')
                                    ? (_openBlock(), _createBlock(_component_q_toggle, {
                                        key: 2,
                                        dense: "",
                                        size: "sm",
                                        name: _ctx.name + '_ic',
                                        label: "Ignore Case",
                                        "true-value": "Y",
                                        "false-value": "N",
                                        modelValue: _ctx.fields[_ctx.name + '_ic'],
                                        "onUpdate:modelValue": $event => ((_ctx.fields[_ctx.name + '_ic']) = $event),
                                        form: _ctx.form
                                      }, null, 8, ["name", "modelValue", "onUpdate:modelValue", "form"]))
                                    : _createCommentVNode("", true)
                                ])
                              ]),
                              _: 1
                            })
                          ]),
                          _: 1
                        }, 8, ["aria-label", "color"])
                      ]),
                      key: "0"
                    }
                  : undefined
              ]), 1032, ["label", "name", "id", "size", "maxlength", "form", "tooltip", "modelValue", "onUpdate:modelValue"]))
            }
        } },
        "m-text-line": { hash: "1dfcbbfd", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, renderSlot: _renderSlot, mergeProps: _mergeProps, createSlots: _createSlots } = Vue

            return function render(_ctx, _cache) {
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_input = _resolveComponent("q-input")

              return (_openBlock(), _createBlock(_component_q_input, _mergeProps({
                dense: "",
                outlined: "",
                "stack-label": "",
                "hide-bottom-space": "",
                "no-error-icon": "",
                label: _ctx.label || undefined,
                prefix: _ctx.prefix,
                "model-value": _ctx.local,
                "onUpdate:modelValue": _ctx.onInput,
                type: _ctx.type,
                for: _ctx.id,
                name: _ctx.name,
                size: _ctx.size,
                maxlength: _ctx.maxlength,
                form: _ctx.form,
                loading: _ctx.loading,
                rules: _ctx.allRules,
                disable: _ctx.disable,
                "bg-color": _ctx.bg,
                mask: _ctx.mask,
                "fill-mask": _ctx.fillMask,
                "reverse-fill-mask": _ctx.reverseFillMask,
                autocapitalize: "off",
                autocomplete: _ctx.autocomplete
              }, _ctx.errorAttrs), _createSlots({
                default: _withCtx(() => [
                  (_ctx.tooltip)
                    ? (_openBlock(), _createBlock(_component_q_tooltip, { key: 0 }, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.tooltip), 1)
                        ]),
                        _: 1
                      }))
                    : _createCommentVNode("", true)
                ]),
                _: 2
              }, [
                (_ctx.$slots.append)
                  ? {
                      name: "append",
                      fn: _withCtx(() => [
                        _renderSlot(_ctx.$slots, "append")
                      ]),
                      key: "0"
                    }
                  : undefined
              ]), 1040, ["label", "prefix", "model-value", "onUpdate:modelValue", "type", "for", "name", "size", "maxlength", "form", "loading", "rules", "disable", "bg-color", "mask", "fill-mask", "reverse-fill-mask", "autocomplete"]))
            }
        } },
        "m-time-range": { hash: "4dde9a37", make: function (Vue) {
            const { createElementVNode: _createElementVNode, resolveComponent: _resolveComponent, createVNode: _createVNode, toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, withCtx: _withCtx, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, renderList: _renderList, Fragment: _Fragment, createElementBlock: _createElementBlock, resolveDirective: _resolveDirective, withDirectives: _withDirectives, withModifiers: _withModifiers, withKeys: _withKeys, normalizeClass: _normalizeClass } = Vue

            return function render(_ctx, _cache) {
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_date = _resolveComponent("q-date")
              const _component_q_popup_proxy = _resolveComponent("q-popup-proxy")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_input = _resolveComponent("q-input")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_menu = _resolveComponent("q-menu")
              const _component_q_field = _resolveComponent("q-field")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_openBlock(), _createElementBlock("div", { class: "m-time-range row no-wrap items-center" }, [
                _createElementVNode("input", {
                  type: "hidden",
                  name: _ctx.fromName,
                  value: _ctx.fields[_ctx.fromName] || '',
                  form: _ctx.form
                }, null, 8, ["name", "value", "form"]),
                _createElementVNode("input", {
                  type: "hidden",
                  name: _ctx.thruName,
                  value: _ctx.fields[_ctx.thruName] || '',
                  form: _ctx.form
                }, null, 8, ["name", "value", "form"]),
                _createVNode(_component_q_field, {
                  dense: "",
                  outlined: "",
                  "stack-label": "",
                  label: _ctx.label,
                  for: _ctx.id,
                  class: "cursor-pointer",
                  style: {"min-width":"14em"},
                  tabindex: "0",
                  role: "button",
                  "aria-haspopup": "dialog",
                  "aria-expanded": _ctx.open ? 'true' : 'false',
                  "aria-label": _ctx.labels.choose + (_ctx.rangeText ? ': ' + _ctx.rangeText : ''),
                  onKeydown: [
                    _withKeys(_withModifiers($event => (_ctx.open = true), ["prevent"]), ["enter"]),
                    _withKeys(_withModifiers($event => (_ctx.open = true), ["prevent"]), ["space"])
                  ]
                }, {
                  prepend: _withCtx(() => [
                    _createVNode(_component_q_icon, {
                      name: "schedule",
                      size: "xs"
                    })
                  ]),
                  control: _withCtx(() => [
                    _createElementVNode("div", {
                      id: _ctx.id,
                      class: "self-center no-outline"
                    }, _toDisplayString(_ctx.rangeText), 9, ["id"])
                  ]),
                  append: _withCtx(() => [
                    _createVNode(_component_q_icon, { name: "arrow_drop_down" })
                  ]),
                  default: _withCtx(() => [
                    (_ctx.tooltip || _ctx.rangeDetail)
                      ? (_openBlock(), _createBlock(_component_q_tooltip, { key: 0 }, {
                          default: _withCtx(() => [
                            _createTextVNode(_toDisplayString(_ctx.tooltip || _ctx.rangeDetail), 1)
                          ]),
                          _: 1
                        }))
                      : _createCommentVNode("", true),
                    _createVNode(_component_q_menu, {
                      modelValue: _ctx.open,
                      "onUpdate:modelValue": $event => ((_ctx.open) = $event),
                      class: "m-time-range-menu",
                      onBeforeShow: _ctx.reset
                    }, {
                      default: _withCtx(() => [
                        _createElementVNode("div", { class: "row no-wrap q-pa-sm q-gutter-md" }, [
                          _createElementVNode("div", {
                            class: "column q-gutter-y-sm",
                            style: {"min-width":"15em"}
                          }, [
                            _createElementVNode("div", { class: "text-caption text-weight-medium" }, _toDisplayString(_ctx.labels.custom), 1),
                            (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.parts, (part) => {
                              return (_openBlock(), _createBlock(_component_q_input, {
                                key: part.key,
                                dense: "",
                                outlined: "",
                                "stack-label": "",
                                label: part.label,
                                modelValue: _ctx.drafts[part.key],
                                "onUpdate:modelValue": $event => ((_ctx.drafts[part.key]) = $event),
                                class: _normalizeClass('m-time-range-' + part.key),
                                onKeydown: _withKeys(_withModifiers(_ctx.apply, ["prevent"]), ["enter"])
                              }, {
                                append: _withCtx(() => [
                                  _createVNode(_component_q_btn, {
                                    flat: "",
                                    round: "",
                                    dense: "",
                                    size: "sm",
                                    icon: "event",
                                    "aria-label": part.pick,
                                    onClick: _withModifiers(() => {}, ["stop"])
                                  }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_popup_proxy, {
                                        cover: "",
                                        "transition-show": "scale",
                                        "transition-hide": "scale"
                                      }, {
                                        default: _withCtx(() => [
                                          _withDirectives(_createVNode(_component_q_date, {
                                            "model-value": _ctx.dayOf(_ctx.drafts[part.key]),
                                            mask: "YYYY-MM-DD",
                                            "today-btn": "",
                                            "onUpdate:modelValue": (day) => { _ctx.drafts[part.key] = day; }
                                          }, null, 8, ["model-value", "onUpdate:modelValue"]), [
                                            [_directive_close_popup]
                                          ])
                                        ]),
                                        _: 2
                                      }, 1024)
                                    ]),
                                    _: 2
                                  }, 1032, ["aria-label", "onClick"])
                                ]),
                                _: 2
                              }, 1032, ["label", "modelValue", "onUpdate:modelValue", "class", "onKeydown"]))
                            }), 128)),
                            _createElementVNode("div", { class: "text-caption text-grey-7" }, _toDisplayString(_ctx.labels.hint), 1),
                            _createVNode(_component_q_btn, {
                              dense: "",
                              unelevated: "",
                              "no-caps": "",
                              color: "primary",
                              class: "m-time-range-apply",
                              label: _ctx.labels.apply,
                              onClick: _ctx.apply
                            }, null, 8, ["label", "onClick"])
                          ]),
                          _createElementVNode("div", { class: "column" }, [
                            _createElementVNode("div", { class: "text-caption text-weight-medium" }, _toDisplayString(_ctx.labels.quick), 1),
                            _createVNode(_component_q_list, {
                              dense: "",
                              class: "m-time-range-quick",
                              style: {"columns":"2"}
                            }, {
                              default: _withCtx(() => [
                                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.quickRanges, (range) => {
                                  return _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                    key: range.from + '|' + range.thru,
                                    clickable: "",
                                    active: range.from === _ctx.fields[_ctx.fromName] && range.thru === (_ctx.fields[_ctx.thruName] || 'now'),
                                    onClick: $event => (_ctx.choose(range))
                                  }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_item_section, null, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(range.text), 1)
                                        ]),
                                        _: 2
                                      }, 1024)
                                    ]),
                                    _: 2
                                  }, 1032, ["active", "onClick"])), [
                                    [_directive_close_popup]
                                  ])
                                }), 128))
                              ]),
                              _: 1
                            })
                          ])
                        ])
                      ]),
                      _: 1
                    }, 8, ["modelValue", "onUpdate:modelValue", "onBeforeShow"])
                  ]),
                  _: 1
                }, 8, ["label", "for", "aria-expanded", "aria-label", "onKeydown"])
              ]))
            }
        } },
        "m-tree-item": { hash: "cca8c87d", make: function (Vue) {
            const { normalizeClass: _normalizeClass, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, createBlock: _createBlock, createElementVNode: _createElementVNode, renderList: _renderList, Fragment: _Fragment, vShow: _vShow, withDirectives: _withDirectives } = Vue

            return function render(_ctx, _cache) {
              const _component_m_link = _resolveComponent("m-link")
              const _component_m_tree_item = _resolveComponent("m-tree-item")

              return (_openBlock(), _createElementBlock("li", {
                id: _ctx.model.id
              }, [
                (_ctx.isFolder)
                  ? (_openBlock(), _createElementBlock("i", {
                      key: 0,
                      onClick: _ctx.toggle,
                      class: _normalizeClass(["fa", {'fa-chevron-right':!_ctx.open, 'fa-chevron-down':_ctx.open}])
                    }, null, 10, ["onClick"]))
                  : (_openBlock(), _createElementBlock("i", {
                      key: 1,
                      class: "fa fa-square-o"
                    })),
                _createTextVNode(),
                _createElementVNode("span", { onClick: _ctx.setSelected }, [
                  (_ctx.linkHref)
                    ? (_openBlock(), _createBlock(_component_m_link, {
                        key: 0,
                        href: _ctx.linkHref,
                        "load-id": _ctx.model.a_attr.loadId,
                        "load-method": _ctx.model.a_attr.loadMethod,
                        class: _normalizeClass({'text-success':_ctx.selected})
                      }, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.model.text), 1)
                        ]),
                        _: 1
                      }, 8, ["href", "load-id", "load-method", "class"]))
                    : (_openBlock(), _createElementBlock("span", {
                        key: 1,
                        class: _normalizeClass({'text-success':_ctx.selected})
                      }, _toDisplayString(_ctx.model.text), 3))
                ], 8, ["onClick"]),
                (_ctx.hasChildren)
                  ? _withDirectives((_openBlock(), _createElementBlock("ul", { key: 2 }, [
                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.children, (child) => {
                        return (_openBlock(), _createBlock(_component_m_tree_item, {
                          key: child.id,
                          model: child,
                          top: _ctx.top
                        }, null, 8, ["model", "top"]))
                      }), 128))
                    ], 512)), [
                      [_vShow, _ctx.open]
                    ])
                  : _createCommentVNode("", true)
              ], 8, ["id"]))
            }
        } },
        "m-tree-lead": { hash: "9cdbbe6a", make: function (Vue) {
            const { normalizeStyle: _normalizeStyle, createElementVNode: _createElementVNode, toDisplayString: _toDisplayString, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, resolveComponent: _resolveComponent, withModifiers: _withModifiers, normalizeClass: _normalizeClass, createBlock: _createBlock } = Vue

            return function render(_ctx, _cache) {
              const _component_q_btn = _resolveComponent("q-btn")

              return (_ctx.t)
                ? (_openBlock(), _createElementBlock("span", {
                    key: 0,
                    class: "m-tree-lead row no-wrap items-center"
                  }, [
                    _createElementVNode("span", {
                      class: "m-tree-indent",
                      style: _normalizeStyle({width: _ctx.t.indent + 'px'})
                    }, null, 4),
                    (_ctx.t.deep)
                      ? (_openBlock(), _createElementBlock("span", {
                          key: 0,
                          class: "m-tree-depth m-muted text-caption"
                        }, _toDisplayString(_ctx.t.level), 1))
                      : _createCommentVNode("", true),
                    (_ctx.t.parent)
                      ? (_openBlock(), _createBlock(_component_q_btn, {
                          key: 1,
                          flat: "",
                          dense: "",
                          round: "",
                          size: "sm",
                          tabindex: "-1",
                          icon: "sym_o_chevron_right",
                          class: _normalizeClass(["m-tree-chevron", {'m-tree-chevron--open': _ctx.t.open}]),
                          loading: _ctx.t.loading,
                          "aria-label": _ctx.t.open ? _ctx.t.closeLabel : _ctx.t.openLabel,
                          onClick: _withModifiers($event => (_ctx.t.toggle()), ["stop"])
                        }, null, 8, ["class", "loading", "aria-label", "onClick"]))
                      : (_openBlock(), _createElementBlock("span", {
                          key: 2,
                          class: "m-tree-gutter"
                        }))
                  ]))
                : _createCommentVNode("", true)
            }
        } },
        "m-tree-top": { hash: "14ff4400", make: function (Vue) {
            const { renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, resolveComponent: _resolveComponent, createBlock: _createBlock } = Vue

            return function render(_ctx, _cache) {
              const _component_m_tree_item = _resolveComponent("m-tree-item")

              return (_openBlock(), _createElementBlock("ul", {
                id: _ctx.id,
                class: "tree-list"
              }, [
                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.itemList, (model) => {
                  return (_openBlock(), _createBlock(_component_m_tree_item, {
                    key: model.id,
                    model: model,
                    top: _ctx.top
                  }, null, 8, ["model", "top"]))
                }), 128))
              ], 8, ["id"]))
            }
        } },
        "m-user-status-dialog": { hash: "8b5ac844", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, createVNode: _createVNode, renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, withKeys: _withKeys, createElementVNode: _createElementVNode, resolveDirective: _resolveDirective, withDirectives: _withDirectives } = Vue

            return function render(_ctx, _cache) {
              const _component_q_card_section = _resolveComponent("q-card-section")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_input = _resolveComponent("q-input")
              const _component_q_select = _resolveComponent("q-select")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_card_actions = _resolveComponent("q-card-actions")
              const _component_q_card = _resolveComponent("q-card")
              const _component_q_dialog = _resolveComponent("q-dialog")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_openBlock(), _createBlock(_component_q_dialog, {
                modelValue: _ctx.open,
                "onUpdate:modelValue": $event => ((_ctx.open) = $event)
              }, {
                default: _withCtx(() => [
                  _createVNode(_component_q_card, { style: {"min-width":"320px","max-width":"96vw"} }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_card_section, { class: "text-subtitle1" }, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.labels.setStatus), 1)
                        ]),
                        _: 1
                      }),
                      _createVNode(_component_q_card_section, { class: "q-pt-none q-gutter-y-sm" }, {
                        default: _withCtx(() => [
                          (_ctx.presets.length)
                            ? (_openBlock(), _createBlock(_component_q_list, {
                                key: 0,
                                dense: "",
                                class: "m-status-presets"
                              }, {
                                default: _withCtx(() => [
                                  (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.presets, (preset, index) => {
                                    return (_openBlock(), _createBlock(_component_q_item, {
                                      key: index,
                                      clickable: "",
                                      dense: "",
                                      "data-preset": index,
                                      onClick: $event => (_ctx.usePreset(preset))
                                    }, {
                                      default: _withCtx(() => [
                                        _createVNode(_component_q_item_section, {
                                          avatar: "",
                                          style: {"min-width":"28px"}
                                        }, {
                                          default: _withCtx(() => [
                                            _createTextVNode(_toDisplayString(preset.emoji), 1)
                                          ]),
                                          _: 2
                                        }, 1024),
                                        _createVNode(_component_q_item_section, null, {
                                          default: _withCtx(() => [
                                            _createTextVNode(_toDisplayString(preset.text), 1)
                                          ]),
                                          _: 2
                                        }, 1024),
                                        _createVNode(_component_q_item_section, {
                                          side: "",
                                          class: "text-caption"
                                        }, {
                                          default: _withCtx(() => [
                                            _createTextVNode(_toDisplayString(_ctx.clearLabel(preset.clearAfter)), 1)
                                          ]),
                                          _: 2
                                        }, 1024)
                                      ]),
                                      _: 2
                                    }, 1032, ["data-preset", "onClick"]))
                                  }), 128))
                                ]),
                                _: 1
                              }))
                            : _createCommentVNode("", true),
                          _createElementVNode("div", { class: "row no-wrap q-gutter-x-sm" }, [
                            _createVNode(_component_q_input, {
                              modelValue: _ctx.emoji,
                              "onUpdate:modelValue": $event => ((_ctx.emoji) = $event),
                              dense: "",
                              outlined: "",
                              "stack-label": "",
                              label: _ctx.labels.emoji,
                              maxlength: "16",
                              style: {"width":"84px"},
                              name: "emoji"
                            }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                            _createVNode(_component_q_input, {
                              modelValue: _ctx.text,
                              "onUpdate:modelValue": $event => ((_ctx.text) = $event),
                              dense: "",
                              outlined: "",
                              "stack-label": "",
                              autofocus: "",
                              class: "col",
                              label: _ctx.labels.statusText,
                              maxlength: "100",
                              name: "statusText",
                              onKeyup: _withKeys(_ctx.save, ["enter"])
                            }, null, 8, ["modelValue", "onUpdate:modelValue", "label", "onKeyup"])
                          ]),
                          _createVNode(_component_q_select, {
                            modelValue: _ctx.clear,
                            "onUpdate:modelValue": $event => ((_ctx.clear) = $event),
                            options: _ctx.clearOptions,
                            "emit-value": "",
                            "map-options": "",
                            dense: "",
                            outlined: "",
                            "stack-label": "",
                            label: _ctx.labels.clearAfter,
                            name: "clearAt"
                          }, null, 8, ["modelValue", "onUpdate:modelValue", "options", "label"])
                        ]),
                        _: 1
                      }),
                      _createVNode(_component_q_card_actions, { align: "right" }, {
                        default: _withCtx(() => [
                          _withDirectives(_createVNode(_component_q_btn, {
                            flat: "",
                            "no-caps": "",
                            label: _ctx.labels.cancel
                          }, null, 8, ["label"]), [
                            [_directive_close_popup]
                          ]),
                          _createVNode(_component_q_btn, {
                            unelevated: "",
                            "no-caps": "",
                            color: "primary",
                            label: _ctx.labels.save,
                            loading: _ctx.saving,
                            id: "m-status-save",
                            onClick: _ctx.save
                          }, null, 8, ["label", "loading", "onClick"])
                        ]),
                        _: 1
                      })
                    ]),
                    _: 1
                  })
                ]),
                _: 1
              }, 8, ["modelValue", "onUpdate:modelValue"]))
            }
        } },
        "m-user-status-menu": { hash: "6a9538e2", make: function (Vue) {
            const { resolveComponent: _resolveComponent, createVNode: _createVNode, withCtx: _withCtx, toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, resolveDirective: _resolveDirective, createBlock: _createBlock, withDirectives: _withDirectives, withModifiers: _withModifiers, createElementVNode: _createElementVNode, renderList: _renderList, normalizeClass: _normalizeClass } = Vue

            return function render(_ctx, _cache) {
              const _component_m_avatar = _resolveComponent("m-avatar")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item_label = _resolveComponent("q-item-label")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_separator = _resolveComponent("q-separator")
              const _component_q_icon = _resolveComponent("q-icon")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_openBlock(), _createElementBlock("div", { class: "m-user-status" }, [
                _createElementVNode("div", { class: "m-status-row row no-wrap items-center" }, [
                  _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                    id: "m-status-current",
                    ref: "current",
                    class: "col",
                    clickable: "",
                    "data-status": "message",
                    title: _ctx.labels.setStatus,
                    onClick: _ctx.openDialog
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_item_section, {
                        avatar: "",
                        class: "q-pr-sm"
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_m_avatar, {
                            name: _ctx.$root.userFullName || _ctx.$root.username,
                            "user-id": _ctx.$root.userId,
                            size: "32px"
                          }, null, 8, ["name", "user-id"])
                        ]),
                        _: 1
                      }),
                      _createVNode(_component_q_item_section, null, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_item_label, { class: "text-weight-medium" }, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.$root.userFullName || _ctx.$root.username), 1)
                            ]),
                            _: 1
                          }),
                          _createVNode(_component_q_item_label, {
                            caption: "",
                            class: "m-status-text"
                          }, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.currentLabel) + " · ", 1),
                              (_ctx.hasText)
                                ? (_openBlock(), _createElementBlock(_Fragment, { key: 0 }, [
                                    _createTextVNode(_toDisplayString(_ctx.me.emoji ? _ctx.me.emoji + ' ' : '') + _toDisplayString(_ctx.me.statusText), 1)
                                  ], 64))
                                : (_openBlock(), _createElementBlock(_Fragment, { key: 1 }, [
                                    _createTextVNode(_toDisplayString(_ctx.labels.setStatus), 1)
                                  ], 64))
                            ]),
                            _: 1
                          })
                        ]),
                        _: 1
                      })
                    ]),
                    _: 1
                  }, 8, ["title", "onClick"])), [
                    [_directive_close_popup]
                  ]),
                  (_ctx.hasText)
                    ? (_openBlock(), _createBlock(_component_q_btn, {
                        key: 0,
                        flat: "",
                        round: "",
                        dense: "",
                        icon: "sym_o_close",
                        class: "q-mr-sm",
                        "data-status": "clear",
                        "aria-label": _ctx.labels.clearStatus,
                        title: _ctx.labels.clearStatus,
                        onClick: _withModifiers(_ctx.clearText, ["stop"])
                      }, null, 8, ["aria-label", "title", "onClick"]))
                    : _createCommentVNode("", true)
                ]),
                _createVNode(_component_q_separator),
                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.options, (option) => {
                  return _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                    key: option.value,
                    dense: "",
                    clickable: "",
                    active: _ctx.current === option.value,
                    "aria-current": _ctx.current === option.value ? 'true' : null,
                    "data-status": option.value,
                    onClick: $event => (_ctx.choose(option.value))
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_item_section, {
                        avatar: "",
                        class: "m-status-avatar"
                      }, {
                        default: _withCtx(() => [
                          _createElementVNode("span", {
                            class: _normalizeClass(["m-status-dot", 'm-presence-' + option.dot])
                          }, null, 2)
                        ]),
                        _: 2
                      }, 1024),
                      _createVNode(_component_q_item_section, null, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(option.label), 1)
                        ]),
                        _: 2
                      }, 1024),
                      (_ctx.current === option.value)
                        ? (_openBlock(), _createBlock(_component_q_item_section, {
                            key: 0,
                            side: ""
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_icon, { name: "sym_o_check" })
                            ]),
                            _: 1
                          }))
                        : _createCommentVNode("", true)
                    ]),
                    _: 2
                  }, 1032, ["active", "aria-current", "data-status", "onClick"])), [
                    [_directive_close_popup]
                  ])
                }), 128))
              ]))
            }
        } }
    });
})(globalThis.moqui);
