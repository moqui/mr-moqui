/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// Generated from the component templates of WebrootCall.js; do not edit. Make it again with
//   UPDATE_GOLDEN=1 cargo test -p moqui-core --lib call_components_are_precompiled
// qvt.applyRenders uses an entry only while its hash matches the template (plans/archive/QvtServerStatic.md, Page build).
(function (moqui) {
    "use strict";
    moqui.qvtRenders = Object.assign(moqui.qvtRenders || {}, {
        "m-call": { hash: "71f60033", make: function (Vue) {
            const { resolveComponent: _resolveComponent, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, createTextVNode: _createTextVNode, withCtx: _withCtx, createVNode: _createVNode, normalizeClass: _normalizeClass, createElementBlock: _createElementBlock, renderList: _renderList, Fragment: _Fragment, normalizeStyle: _normalizeStyle, withModifiers: _withModifiers, resolveDirective: _resolveDirective, withDirectives: _withDirectives } = Vue

            return function render(_ctx, _cache) {
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_chip = _resolveComponent("q-chip")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_space = _resolveComponent("q-space")
              const _component_m_call_network = _resolveComponent("m-call-network")
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_banner = _resolveComponent("q-banner")
              const _component_m_call_context = _resolveComponent("m-call-context")
              const _component_m_transcript_save = _resolveComponent("m-transcript-save")
              const _component_m_call_video = _resolveComponent("m-call-video")
              const _component_q_linear_progress = _resolveComponent("q-linear-progress")
              const _component_q_select = _resolveComponent("q-select")
              const _component_q_toggle = _resolveComponent("q-toggle")
              const _component_m_ext_actions = _resolveComponent("m-ext-actions")
              const _component_m_call_presentation = _resolveComponent("m-call-presentation")
              const _component_m_call_presenter = _resolveComponent("m-call-presenter")
              const _component_m_call_compact = _resolveComponent("m-call-compact")
              const _component_m_call_agent_face = _resolveComponent("m-call-agent-face")
              const _component_q_badge = _resolveComponent("q-badge")
              const _component_q_item_label = _resolveComponent("q-item-label")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_menu = _resolveComponent("q-menu")
              const _component_m_call_actions = _resolveComponent("m-call-actions")
              const _component_m_avatar = _resolveComponent("m-avatar")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_openBlock(), _createElementBlock("div", {
                class: _normalizeClass(["m-call column no-wrap", _ctx.fullScreen ? 'm-call-full' : _ctx.float ? 'm-call-float' : 'q-gutter-sm']),
                "data-call-keys": "",
                style: _normalizeStyle(_ctx.fullScreen ? 'position:fixed;inset:0;z-index:2500;background:#111;color:#fff;padding:8px;overflow:auto' : '')
              }, [
                (!(_ctx.inThis && _ctx.compactLayout))
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 0,
                      class: "row items-center"
                    }, [
                      (_ctx.panel)
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 0,
                            flat: "",
                            round: "",
                            dense: "",
                            icon: "sym_o_close",
                            class: "q-mr-xs",
                            "aria-label": _ctx.t('Close the panel'),
                            onClick: $event => (_ctx.moquiCall().closePanel())
                          }, null, 8, ["aria-label", "onClick"]))
                        : _createCommentVNode("", true),
                      _createElementVNode("div", { class: "text-h6 q-mr-md" }, _toDisplayString(_ctx.moquiCall().titleOf(_ctx.known)), 1),
                      _createVNode(_component_q_chip, {
                        dense: "",
                        square: "",
                        color: _ctx.known && _ctx.known.status === 'ended' ? 'grey-6' : 'positive',
                        "text-color": "white"
                      }, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.stateText), 1)
                        ]),
                        _: 1
                      }, 8, ["color"]),
                      (_ctx.recording)
                        ? (_openBlock(), _createBlock(_component_q_chip, {
                            key: 1,
                            dense: "",
                            square: "",
                            color: _ctx.recording.state === 'recording' ? 'negative' : 'warning',
                            "text-color": "white",
                            icon: "sym_o_fiber_manual_record",
                            class: "m-call-recording"
                          }, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.recordingText), 1)
                            ]),
                            _: 1
                          }, 8, ["color"]))
                        : _createCommentVNode("", true),
                      (_ctx.known && _ctx.known.encryptionMode)
                        ? (_openBlock(), _createBlock(_component_q_chip, {
                            key: 2,
                            dense: "",
                            square: "",
                            class: _normalizeClass(_ctx.e2ee ? 'm-call-encryption m-call-e2ee m-tonal text-positive' : 'm-call-encryption m-tonal'),
                            icon: _ctx.label.icon,
                            "data-e2ee": _ctx.label.state
                          }, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.label.short), 1),
                              _createVNode(_component_q_tooltip, { "max-width": "320px" }, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.label.banner) + " " + _toDisplayString(_ctx.encryptionTip), 1)
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["class", "icon", "data-e2ee"]))
                        : _createCommentVNode("", true),
                      (_ctx.inThis)
                        ? (_openBlock(), _createElementBlock("span", {
                            key: 3,
                            class: "text-caption q-ml-sm"
                          }, _toDisplayString(_ctx.elapsed), 1))
                        : _createCommentVNode("", true),
                      _createVNode(_component_q_space),
                      (_ctx.inThis)
                        ? (_openBlock(), _createBlock(_component_m_call_network, { key: 4 }))
                        : _createCommentVNode("", true),
                      (_ctx.inThis)
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 5,
                            flat: "",
                            round: "",
                            dense: "",
                            icon: "sym_o_picture_in_picture_alt",
                            class: "q-ml-xs m-call-pip",
                            "aria-label": _ctx.t('Picture in picture'),
                            onClick: $event => (_ctx.moquiCall().openPip())
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_tooltip, null, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.canPip ? _ctx.t('Picture in picture') : _ctx.t('A small call window')), 1)
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["aria-label", "onClick"]))
                        : _createCommentVNode("", true)
                    ]))
                  : _createCommentVNode("", true),
                (_ctx.inThis && _ctx.call.videoPrompt)
                  ? (_openBlock(), _createBlock(_component_q_banner, {
                      key: 1,
                      dense: "",
                      rounded: "",
                      class: "m-tonal m-call-video-prompt"
                    }, {
                      avatar: _withCtx(() => [
                        _createVNode(_component_q_icon, {
                          name: _ctx.call.videoPrompt.on ? 'sym_o_videocam' : 'sym_o_videocam_off'
                        }, null, 8, ["name"])
                      ]),
                      action: _withCtx(() => [
                        _createVNode(_component_q_btn, {
                          flat: "",
                          "no-caps": "",
                          color: "primary",
                          label: _ctx.call.videoPrompt.on ? _ctx.t('Turn on my video') : _ctx.t('Turn off my video'),
                          onClick: $event => (_ctx.moquiCall().answerPrompt(true))
                        }, null, 8, ["label", "onClick"]),
                        _createVNode(_component_q_btn, {
                          flat: "",
                          "no-caps": "",
                          label: _ctx.t('Not now'),
                          onClick: $event => (_ctx.moquiCall().answerPrompt(false))
                        }, null, 8, ["label", "onClick"])
                      ]),
                      default: _withCtx(() => [
                        _createTextVNode(_toDisplayString(_ctx.promptText), 1)
                      ]),
                      _: 1
                    }))
                  : _createCommentVNode("", true),
                (_ctx.inThis && _ctx.heldBy.length)
                  ? (_openBlock(), _createBlock(_component_q_banner, {
                      key: 2,
                      dense: "",
                      rounded: "",
                      class: "m-tonal text-warning m-call-held-by"
                    }, {
                      avatar: _withCtx(() => [
                        _createVNode(_component_q_icon, { name: "sym_o_phone_paused" })
                      ]),
                      default: _withCtx(() => [
                        _createTextVNode(_toDisplayString(_ctx.heldBy.join(', ')) + " " + _toDisplayString(_ctx.t('put the call on hold')), 1)
                      ]),
                      _: 1
                    }))
                  : _createCommentVNode("", true),
                (_ctx.call.error && _ctx.inThis)
                  ? (_openBlock(), _createBlock(_component_q_banner, {
                      key: 3,
                      dense: "",
                      rounded: "",
                      class: "m-tonal text-warning"
                    }, {
                      default: _withCtx(() => [
                        _createTextVNode(_toDisplayString(_ctx.call.error), 1)
                      ]),
                      _: 1
                    }))
                  : _createCommentVNode("", true),
                (_ctx.offline && !_ctx.inThis)
                  ? (_openBlock(), _createBlock(_component_q_banner, {
                      key: 4,
                      dense: "",
                      rounded: "",
                      class: "m-tonal text-warning m-call-offline"
                    }, {
                      avatar: _withCtx(() => [
                        _createVNode(_component_q_icon, { name: "sym_o_cloud_off" })
                      ]),
                      default: _withCtx(() => [
                        _createTextVNode(_toDisplayString(_ctx.offlineText), 1)
                      ]),
                      _: 1
                    }))
                  : _createCommentVNode("", true),
                (_ctx.keysInShell && !_ctx.inThis && _ctx.canJoin)
                  ? (_openBlock(), _createBlock(_component_q_banner, {
                      key: 5,
                      dense: "",
                      rounded: "",
                      class: "m-tonal m-call-in-shell"
                    }, {
                      avatar: _withCtx(() => [
                        _createVNode(_component_q_icon, { name: "sym_o_lock" })
                      ]),
                      action: _withCtx(() => [
                        _createVNode(_component_q_btn, {
                          flat: "",
                          "no-caps": "",
                          color: "primary",
                          icon: "sym_o_open_in_new",
                          label: _ctx.openInShellLabel,
                          onClick: _ctx.openInShell
                        }, null, 8, ["label", "onClick"])
                      ]),
                      default: _withCtx(() => [
                        _createTextVNode(_toDisplayString(_ctx.inShellText), 1)
                      ]),
                      _: 1
                    }))
                  : _createCommentVNode("", true),
                (!_ctx.keysInShell && (_ctx.e2eeNotice || (_ctx.e2eeUnsupported && !_ctx.inThis && _ctx.canJoin)))
                  ? (_openBlock(), _createBlock(_component_q_banner, {
                      key: 6,
                      dense: "",
                      rounded: "",
                      class: "m-tonal text-negative m-call-e2ee-notice"
                    }, {
                      avatar: _withCtx(() => [
                        _createVNode(_component_q_icon, { name: "sym_o_lock" })
                      ]),
                      default: _withCtx(() => [
                        _createTextVNode(_toDisplayString(_ctx.e2eeNotice || _ctx.t('This call is end-to-end encrypted, and this browser cannot encrypt call media (it has no RTCRtpScriptTransform). Join it from a current Chrome, Edge, Firefox or Safari.')), 1)
                      ]),
                      _: 1
                    }))
                  : _createCommentVNode("", true),
                (_ctx.inThis && _ctx.e2ee && _ctx.callKeys && _ctx.callKeys.error)
                  ? (_openBlock(), _createBlock(_component_q_banner, {
                      key: 7,
                      dense: "",
                      rounded: "",
                      class: "m-tonal text-warning"
                    }, {
                      default: _withCtx(() => [
                        _createTextVNode(_toDisplayString(_ctx.callKeys.error), 1)
                      ]),
                      _: 1
                    }))
                  : _createCommentVNode("", true),
                (_ctx.inThis && _ctx.e2ee && _ctx.callKeys && _ctx.callKeys.unverified && _ctx.callKeys.unverified.length)
                  ? (_openBlock(), _createBlock(_component_q_banner, {
                      key: 8,
                      dense: "",
                      rounded: "",
                      class: "m-tonal text-warning m-call-unverified"
                    }, {
                      avatar: _withCtx(() => [
                        _createVNode(_component_q_icon, { name: "sym_o_gpp_maybe" })
                      ]),
                      default: _withCtx(() => [
                        _createTextVNode(_toDisplayString(_ctx.t('Not verified: a device in this call gets its keys though you have not verified it. Verify it in Settings, My devices, if you do not know it:')) + " " + _toDisplayString(_ctx.callKeys.unverified.map((u) => ((_ctx.known && _ctx.known.participants || []).find((p) => p.userId === u.userId) || {}).displayName || u.userId).join(', ')), 1)
                      ]),
                      _: 1
                    }))
                  : _createCommentVNode("", true),
                (_ctx.known && _ctx.known.kind === 'phone')
                  ? (_openBlock(), _createBlock(_component_m_call_context, {
                      key: 9,
                      "call-session-id": _ctx.callSessionId
                    }, null, 8, ["call-session-id"]))
                  : _createCommentVNode("", true),
                (_ctx.recording && _ctx.inThis)
                  ? (_openBlock(), _createBlock(_component_q_banner, {
                      key: 10,
                      dense: "",
                      rounded: "",
                      class: "m-tonal m-call-recording-notice"
                    }, {
                      avatar: _withCtx(() => [
                        _createVNode(_component_q_icon, {
                          name: "sym_o_fiber_manual_record",
                          color: "negative"
                        })
                      ]),
                      action: _withCtx(() => [
                        (_ctx.needsAck || _ctx.withdrawn)
                          ? (_openBlock(), _createBlock(_component_q_btn, {
                              key: 0,
                              flat: "",
                              "no-caps": "",
                              color: "primary",
                              label: _ctx.withdrawn ? _ctx.t('Consent again') : _ctx.t('Acknowledge'),
                              onClick: $event => (_ctx.recAction('ackRecording'))
                            }, null, 8, ["label", "onClick"]))
                          : _createCommentVNode("", true),
                        (!_ctx.withdrawn)
                          ? (_openBlock(), _createBlock(_component_q_btn, {
                              key: 1,
                              flat: "",
                              "no-caps": "",
                              color: "negative",
                              label: _ctx.t('Withdraw consent'),
                              onClick: $event => (_ctx.recAction('withdrawRecording'))
                            }, null, 8, ["label", "onClick"]))
                          : _createCommentVNode("", true)
                      ]),
                      default: _withCtx(() => [
                        _createTextVNode(_toDisplayString(_ctx.withdrawn ? _ctx.t('You withdrew your consent: the recording is paused while you are in the call.') : _ctx.needsAck ? _ctx.t('This call is being recorded. The recording waits until everyone in the call acknowledges.') : _ctx.t('This call is being recorded. Staying in the call is consent.')), 1)
                      ]),
                      _: 1
                    }))
                  : _createCommentVNode("", true),
                (_ctx.rec && _ctx.rec.failed && _ctx.inThis)
                  ? (_openBlock(), _createBlock(_component_q_banner, {
                      key: 11,
                      dense: "",
                      rounded: "",
                      class: "m-tonal text-warning"
                    }, {
                      default: _withCtx(() => [
                        _createTextVNode(_toDisplayString(_ctx.t('The recording stopped: the recorder failed. The call goes on.')), 1)
                      ]),
                      _: 1
                    }))
                  : _createCommentVNode("", true),
                (_ctx.inThis && _ctx.call.captions.transcript)
                  ? (_openBlock(), _createBlock(_component_q_banner, {
                      key: 12,
                      dense: "",
                      rounded: "",
                      class: "m-tonal m-call-transcript-notice"
                    }, {
                      avatar: _withCtx(() => [
                        _createVNode(_component_q_icon, {
                          name: "sym_o_description",
                          color: "primary"
                        })
                      ]),
                      action: _withCtx(() => [
                        (_ctx.call.captions.transcript.ackRequired && !(_ctx.call.captions.myTranscript && _ctx.call.captions.myTranscript.acknowledged) || (_ctx.call.captions.myTranscript && _ctx.call.captions.myTranscript.withdrawn))
                          ? (_openBlock(), _createBlock(_component_q_btn, {
                              key: 0,
                              flat: "",
                              "no-caps": "",
                              color: "primary",
                              class: "m-call-transcript-ack",
                              label: _ctx.call.captions.myTranscript && _ctx.call.captions.myTranscript.withdrawn ? _ctx.t('Consent again') : _ctx.t('Acknowledge'),
                              onClick: $event => (_ctx.moquiCall().transcriptAction('ackTranscript'))
                            }, null, 8, ["label", "onClick"]))
                          : _createCommentVNode("", true),
                        (!(_ctx.call.captions.myTranscript && _ctx.call.captions.myTranscript.withdrawn))
                          ? (_openBlock(), _createBlock(_component_q_btn, {
                              key: 1,
                              flat: "",
                              "no-caps": "",
                              color: "negative",
                              class: "m-call-transcript-withdraw",
                              label: _ctx.t('Withdraw consent'),
                              onClick: $event => (_ctx.moquiCall().transcriptAction('withdrawTranscript'))
                            }, null, 8, ["label", "onClick"]))
                          : _createCommentVNode("", true)
                      ]),
                      default: _withCtx(() => [
                        _createTextVNode(_toDisplayString(_ctx.moquiCall().transcriptText(_ctx.call.captions)), 1)
                      ]),
                      _: 1
                    }))
                  : _createCommentVNode("", true),
                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList((_ctx.inThis || _ctx.isHost) ? _ctx.waiting : [], (p) => {
                  return (_openBlock(), _createBlock(_component_q_banner, {
                    key: 'w' + p.callParticipantId,
                    dense: "",
                    rounded: "",
                    class: "m-tonal"
                  }, {
                    avatar: _withCtx(() => [
                      _createVNode(_component_q_icon, { name: "sym_o_person_add" })
                    ]),
                    action: _withCtx(() => [
                      _createVNode(_component_q_btn, {
                        flat: "",
                        "no-caps": "",
                        color: "positive",
                        label: _ctx.t('Let in'),
                        onClick: $event => (_ctx.admit(p, true))
                      }, null, 8, ["label", "onClick"]),
                      _createVNode(_component_q_btn, {
                        flat: "",
                        "no-caps": "",
                        color: "negative",
                        label: _ctx.t('Turn away'),
                        onClick: $event => (_ctx.admit(p, false))
                      }, null, 8, ["label", "onClick"])
                    ]),
                    default: _withCtx(() => [
                      _createTextVNode(_toDisplayString(p.displayName) + " " + _toDisplayString(_ctx.t('is waiting to join')), 1)
                    ]),
                    _: 2
                  }, 1024))
                }), 128)),
                (!_ctx.known && !_ctx.loading && !_ctx.offline)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 13,
                      class: "m-muted"
                    }, _toDisplayString(_ctx.t('Call not found')), 1))
                  : _createCommentVNode("", true),
                (_ctx.known && _ctx.known.status === 'ended' && _ctx.known.transcriptSavable)
                  ? (_openBlock(), _createBlock(_component_q_banner, {
                      key: 14,
                      dense: "",
                      rounded: "",
                      class: "m-tonal m-call-transcript-ended"
                    }, {
                      avatar: _withCtx(() => [
                        _createVNode(_component_q_icon, {
                          name: "sym_o_description",
                          color: "primary"
                        })
                      ]),
                      action: _withCtx(() => [
                        _createVNode(_component_q_btn, {
                          flat: "",
                          "no-caps": "",
                          color: "primary",
                          icon: "sym_o_save",
                          class: "m-call-transcript-save-ended",
                          label: _ctx.t('Save the transcript'),
                          onClick: $event => (_ctx.transcriptSave = true)
                        }, null, 8, ["label", "onClick"])
                      ]),
                      default: _withCtx(() => [
                        _createTextVNode(_toDisplayString(_ctx.t('A transcript of this call was kept for its hosts. Save it to Knowledge or your Files before it expires.')), 1)
                      ]),
                      _: 1
                    }))
                  : _createCommentVNode("", true),
                (_ctx.known && _ctx.known.status === 'ended' && _ctx.known.transcriptSavable)
                  ? (_openBlock(), _createBlock(_component_m_transcript_save, {
                      key: 15,
                      modelValue: _ctx.transcriptSave,
                      "onUpdate:modelValue": $event => ((_ctx.transcriptSave) = $event),
                      source: {callSessionId: _ctx.callSessionId},
                      request: _ctx.transcriptRequest
                    }, null, 8, ["modelValue", "onUpdate:modelValue", "source", "request"]))
                  : _createCommentVNode("", true),
                (_ctx.known && !_ctx.inThis && _ctx.canJoin && !_ctx.keysInShell)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 16,
                      class: "row q-col-gutter-md"
                    }, [
                      _createElementVNode("div", {
                        class: _normalizeClass(_ctx.compactLayout ? 'col-12' : 'col-12 col-md-7')
                      }, [
                        _createElementVNode("div", { style: {"background":"#000","aspect-ratio":"16/9","border-radius":"8px","overflow":"hidden"} }, [
                          (_ctx.preview && _ctx.preview.getVideoTracks().length)
                            ? (_openBlock(), _createBlock(_component_m_call_video, {
                                key: 0,
                                stream: _ctx.preview,
                                muted: "",
                                mirror: "",
                                style: {"width":"100%","height":"100%","object-fit":"cover"}
                              }, null, 8, ["stream"]))
                            : (_openBlock(), _createElementBlock("div", {
                                key: 1,
                                class: "fit flex flex-center text-white"
                              }, _toDisplayString(_ctx.preview ? _ctx.t('Camera off') : _ctx.t('No camera or no permission for it')), 1))
                        ]),
                        _createVNode(_component_q_linear_progress, {
                          value: _ctx.level,
                          class: "q-mt-xs",
                          color: "positive",
                          "aria-label": _ctx.t('Microphone level')
                        }, null, 8, ["value", "aria-label"])
                      ], 2),
                      _createElementVNode("div", {
                        class: _normalizeClass(["column q-gutter-sm", _ctx.compactLayout ? 'col-12' : 'col-12 col-md-5'])
                      }, [
                        _createVNode(_component_q_select, {
                          dense: "",
                          outlined: "",
                          "emit-value": "",
                          "map-options": "",
                          label: _ctx.t('Microphone'),
                          options: _ctx.audioInputs.map(d => ({value: d.deviceId, label: d.label || _ctx.t('Microphone')})),
                          "model-value": _ctx.call.settings.audioIn,
                          "onUpdate:modelValue": v => _ctx.pick({audioIn: v})
                        }, null, 8, ["label", "options", "model-value", "onUpdate:modelValue"]),
                        _createVNode(_component_q_select, {
                          dense: "",
                          outlined: "",
                          "emit-value": "",
                          "map-options": "",
                          label: _ctx.t('Camera'),
                          options: _ctx.videoInputs.map(d => ({value: d.deviceId, label: d.label || _ctx.t('Camera')})),
                          "model-value": _ctx.call.settings.videoIn,
                          "onUpdate:modelValue": v => _ctx.pick({videoIn: v})
                        }, null, 8, ["label", "options", "model-value", "onUpdate:modelValue"]),
                        _createVNode(_component_q_toggle, {
                          modelValue: _ctx.video,
                          "onUpdate:modelValue": [$event => ((_ctx.video) = $event), $event => (_ctx.pick({}))],
                          label: _ctx.t('Join with video')
                        }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                        (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.elsewhereLegs, (leg, i) => {
                          return (_openBlock(), _createBlock(_component_q_btn, {
                            key: leg.callLegId,
                            unelevated: "",
                            color: "primary",
                            icon: "sym_o_devices",
                            class: "m-call-move",
                            disable: _ctx.e2eeUnsupported || _ctx.offline,
                            label: _ctx.moveLabel(_ctx.elsewhereLegs, i),
                            onClick: $event => (_ctx.moveHere(leg))
                          }, null, 8, ["disable", "label", "onClick"]))
                        }), 128)),
                        (_ctx.elsewhereLive)
                          ? (_openBlock(), _createBlock(_component_q_btn, {
                              key: 0,
                              outline: "",
                              color: "primary",
                              icon: "sym_o_add_call",
                              class: "m-call-here-too",
                              disable: _ctx.e2eeUnsupported || _ctx.offline,
                              label: _ctx.t('Join here too'),
                              onClick: _ctx.joinHereToo
                            }, null, 8, ["disable", "label", "onClick"]))
                          : _createCommentVNode("", true),
                        (_ctx.elsewhereLive)
                          ? (_openBlock(), _createElementBlock("div", {
                              key: 1,
                              class: "text-caption m-muted"
                            }, _toDisplayString(_ctx.t('You are in this call in another tab or on another device.')) + " " + _toDisplayString(_ctx.hereTooText), 1))
                          : (_openBlock(), _createBlock(_component_q_btn, {
                              key: 2,
                              unelevated: "",
                              color: "primary",
                              icon: "sym_o_call",
                              disable: _ctx.e2eeUnsupported || _ctx.offline,
                              label: _ctx.known.myLegStatus === 'offered' ? _ctx.t('Answer') : _ctx.t('Join'),
                              onClick: _ctx.join
                            }, null, 8, ["disable", "label", "onClick"])),
                        (_ctx.canLeave)
                          ? (_openBlock(), _createBlock(_component_q_btn, {
                              key: 3,
                              flat: "",
                              color: "negative",
                              icon: "sym_o_call_end",
                              class: "m-call-leave-elsewhere",
                              label: _ctx.t('Leave'),
                              onClick: _ctx.leaveElsewhere
                            }, null, 8, ["label", "onClick"]))
                          : _createCommentVNode("", true),
                        _createVNode(_component_m_ext_actions, {
                          as: "buttons",
                          slot: "call-actions",
                          path: _ctx.extPath,
                          item: _ctx.extItem
                        }, null, 8, ["path", "item"])
                      ], 2)
                    ]))
                  : _createCommentVNode("", true),
                (_ctx.inThis && !_ctx.compactLayout)
                  ? (_openBlock(), _createBlock(_component_m_call_presentation, {
                      key: 17,
                      view: _ctx.known
                    }, null, 8, ["view"]))
                  : _createCommentVNode("", true),
                (_ctx.inThis && _ctx.known)
                  ? (_openBlock(), _createBlock(_component_m_call_presenter, {
                      key: 18,
                      view: _ctx.known
                    }, null, 8, ["view"]))
                  : _createCommentVNode("", true),
                (_ctx.inThis && _ctx.compactLayout && _ctx.known)
                  ? (_openBlock(), _createBlock(_component_m_call_compact, {
                      key: 19,
                      view: _ctx.known,
                      panel: _ctx.panel || _ctx.float,
                      float: _ctx.float,
                      label: _ctx.label
                    }, null, 8, ["view", "panel", "float", "label"]))
                  : _createCommentVNode("", true),
                (_ctx.inThis && !_ctx.compactLayout && _ctx.mainTile && !(_ctx.moquiCall().shareKind(_ctx.call.stage.kind) && _ctx.call.stage.callLegId !== _ctx.call.legId))
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 20,
                      style: {"height":"60vh"},
                      class: "q-mb-sm"
                    }, [
                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList([_ctx.mainTile], (tile) => {
                        return (_openBlock(), _createElementBlock("div", {
                          key: 'main' + tile.key,
                          class: "fit"
                        }, [
                          _createElementVNode("div", {
                            class: "m-call-tile",
                            style: _normalizeStyle(_ctx.tileStyle(tile))
                          }, [
                            (tile.stream)
                              ? (_openBlock(), _createBlock(_component_m_call_video, {
                                  key: 0,
                                  stream: tile.stream,
                                  muted: "",
                                  mirror: !!tile.mirror,
                                  style: _normalizeStyle(tile.screen ? 'width:100%;height:100%;object-fit:contain' : 'width:100%;height:100%;object-fit:cover')
                                }, null, 8, ["stream", "mirror", "style"]))
                              : (tile.agent && _ctx.call.agentFaceVersion)
                                ? (_openBlock(), _createBlock(_component_m_call_agent_face, {
                                    key: 1,
                                    "leg-id": tile.legId,
                                    name: tile.name,
                                    version: _ctx.call.agentFaceVersion,
                                    class: "fit"
                                  }, null, 8, ["leg-id", "name", "version"]))
                                : (_openBlock(), _createElementBlock("div", {
                                    key: 2,
                                    class: "fit flex flex-center text-white text-subtitle1"
                                  }, [
                                    (tile.phone)
                                      ? (_openBlock(), _createBlock(_component_q_icon, {
                                          key: 0,
                                          name: "sym_o_call",
                                          class: "q-mr-xs"
                                        }))
                                      : _createCommentVNode("", true),
                                    _createTextVNode(_toDisplayString(tile.name), 1)
                                  ])),
                            (tile.reaction)
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 3,
                                  class: "absolute-center text-h3"
                                }, _toDisplayString(tile.reaction), 1))
                              : _createCommentVNode("", true),
                            (tile.audioOnly)
                              ? (_openBlock(), _createBlock(_component_q_chip, {
                                  key: 4,
                                  dense: "",
                                  square: "",
                                  class: "absolute-top-right q-ma-xs",
                                  color: "grey-9",
                                  "text-color": "white",
                                  icon: "sym_o_signal_cellular_alt_1_bar"
                                }, {
                                  default: _withCtx(() => [
                                    _createTextVNode(_toDisplayString(_ctx.t('Audio only: low bandwidth')), 1)
                                  ]),
                                  _: 1
                                }))
                              : _createCommentVNode("", true),
                            (tile.own)
                              ? (_openBlock(), _createBlock(_component_q_btn, {
                                  key: 5,
                                  flat: "",
                                  dense: "",
                                  "no-caps": "",
                                  size: "sm",
                                  "text-color": "white",
                                  class: "absolute-bottom-right q-ma-xs m-call-hear-tab",
                                  icon: tile.heard ? 'sym_o_volume_up' : 'sym_o_volume_off',
                                  "aria-pressed": tile.heard ? 'true' : 'false',
                                  label: tile.heard ? _ctx.t('Stop hearing this tab') : _ctx.t('Hear this tab'),
                                  onClick: $event => (_ctx.hearTab(tile))
                                }, null, 8, ["icon", "aria-pressed", "label", "onClick"]))
                              : _createCommentVNode("", true),
                            _createElementVNode("div", { class: "absolute-bottom-left q-pa-xs text-white text-caption" }, [
                              _createTextVNode(_toDisplayString(tile.name), 1),
                              (tile.muted)
                                ? (_openBlock(), _createBlock(_component_q_icon, {
                                    key: 0,
                                    name: "sym_o_mic_off",
                                    class: "q-ml-xs"
                                  }))
                                : _createCommentVNode("", true),
                              (tile.hand)
                                ? (_openBlock(), _createBlock(_component_q_icon, {
                                    key: 1,
                                    name: "sym_o_back_hand",
                                    color: "warning",
                                    class: "q-ml-xs"
                                  }))
                                : _createCommentVNode("", true)
                            ])
                          ], 4)
                        ]))
                      }), 128))
                    ]))
                  : _createCommentVNode("", true),
                (_ctx.inThis && !_ctx.compactLayout)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 21,
                      style: _normalizeStyle(_ctx.gridStyle)
                    }, [
                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.stripTiles, (tile) => {
                        return (_openBlock(), _createElementBlock("div", {
                          key: tile.key
                        }, [
                          _createElementVNode("div", {
                            class: "m-call-tile",
                            style: _normalizeStyle(_ctx.tileStyle(tile))
                          }, [
                            (tile.stream)
                              ? (_openBlock(), _createBlock(_component_m_call_video, {
                                  key: 0,
                                  stream: tile.stream,
                                  muted: "",
                                  mirror: !!tile.mirror,
                                  style: _normalizeStyle(tile.screen ? 'width:100%;height:100%;object-fit:contain' : 'width:100%;height:100%;object-fit:cover')
                                }, null, 8, ["stream", "mirror", "style"]))
                              : (tile.agent && _ctx.call.agentFaceVersion)
                                ? (_openBlock(), _createBlock(_component_m_call_agent_face, {
                                    key: 1,
                                    "leg-id": tile.legId,
                                    name: tile.name,
                                    version: _ctx.call.agentFaceVersion,
                                    class: "fit"
                                  }, null, 8, ["leg-id", "name", "version"]))
                                : (_openBlock(), _createElementBlock("div", {
                                    key: 2,
                                    class: "fit flex flex-center text-white text-subtitle1"
                                  }, [
                                    (tile.phone)
                                      ? (_openBlock(), _createBlock(_component_q_icon, {
                                          key: 0,
                                          name: "sym_o_call",
                                          class: "q-mr-xs"
                                        }))
                                      : _createCommentVNode("", true),
                                    _createTextVNode(_toDisplayString(tile.name), 1)
                                  ])),
                            (tile.reaction)
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 3,
                                  class: "absolute-center text-h3"
                                }, _toDisplayString(tile.reaction), 1))
                              : _createCommentVNode("", true),
                            (tile.audioOnly)
                              ? (_openBlock(), _createBlock(_component_q_chip, {
                                  key: 4,
                                  dense: "",
                                  square: "",
                                  class: "absolute-top-right q-ma-xs",
                                  color: "grey-9",
                                  "text-color": "white",
                                  icon: "sym_o_signal_cellular_alt_1_bar"
                                }, {
                                  default: _withCtx(() => [
                                    _createTextVNode(_toDisplayString(_ctx.t('Audio only: low bandwidth')), 1)
                                  ]),
                                  _: 1
                                }))
                              : _createCommentVNode("", true),
                            (tile.own)
                              ? (_openBlock(), _createBlock(_component_q_btn, {
                                  key: 5,
                                  flat: "",
                                  dense: "",
                                  "no-caps": "",
                                  size: "sm",
                                  "text-color": "white",
                                  class: "absolute-bottom-right q-ma-xs m-call-hear-tab",
                                  icon: tile.heard ? 'sym_o_volume_up' : 'sym_o_volume_off',
                                  "aria-pressed": tile.heard ? 'true' : 'false',
                                  label: tile.heard ? _ctx.t('Stop hearing this tab') : _ctx.t('Hear this tab'),
                                  onClick: $event => (_ctx.hearTab(tile))
                                }, null, 8, ["icon", "aria-pressed", "label", "onClick"]))
                              : _createCommentVNode("", true),
                            _createElementVNode("div", { class: "absolute-bottom-left q-pa-xs text-white text-caption" }, [
                              _createTextVNode(_toDisplayString(tile.name), 1),
                              (tile.muted)
                                ? (_openBlock(), _createBlock(_component_q_icon, {
                                    key: 0,
                                    name: "sym_o_mic_off",
                                    class: "q-ml-xs"
                                  }))
                                : _createCommentVNode("", true),
                              (tile.hand)
                                ? (_openBlock(), _createBlock(_component_q_icon, {
                                    key: 1,
                                    name: "sym_o_back_hand",
                                    color: "warning",
                                    class: "q-ml-xs"
                                  }))
                                : _createCommentVNode("", true)
                            ])
                          ], 4)
                        ]))
                      }), 128))
                    ], 4))
                  : _createCommentVNode("", true),
                (_ctx.inThis && !_ctx.compactLayout && !_ctx.remotes.length)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 22,
                      class: "m-muted"
                    }, _toDisplayString(_ctx.call.phase === 'connected' ? _ctx.t('Waiting for the others') : _ctx.t('Connecting')), 1))
                  : _createCommentVNode("", true),
                (_ctx.inThis && !_ctx.compactLayout && (_ctx.call.captions.on || _ctx.call.captions.unavailable || _ctx.call.looks.length))
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 23,
                      class: "m-call-captions q-pa-sm rounded-borders",
                      style: {"background":"rgba(0,0,0,.78)","color":"#fff"},
                      "aria-live": "polite"
                    }, [
                      (_ctx.call.captions.on || _ctx.call.captions.unavailable)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 0,
                            class: "text-caption",
                            style: {"opacity":".85"}
                          }, [
                            _createVNode(_component_q_icon, {
                              name: "sym_o_closed_caption",
                              class: "q-mr-xs"
                            }),
                            _createTextVNode(_toDisplayString(_ctx.captionNotice), 1)
                          ]))
                        : _createCommentVNode("", true),
                      (_ctx.call.captions.on && _ctx.call.captions.assistWatch)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 1,
                            class: "m-call-watch text-caption"
                          }, [
                            _createVNode(_component_q_icon, {
                              name: "sym_o_smart_display",
                              class: "q-mr-xs"
                            }),
                            _createTextVNode(_toDisplayString(_ctx.t('Assist may watch: while it talks with someone it sees the shared screen, or the camera of who speaks')), 1),
                            (_ctx.call.captions.watched)
                              ? (_openBlock(), _createElementBlock("strong", {
                                  key: 0,
                                  class: "m-call-watched"
                                }, _toDisplayString(' ' + (_ctx.call.captions.watched === 'screen' ? _ctx.t('It sees your screen now.') : _ctx.t('It sees your camera now.'))), 1))
                              : _createCommentVNode("", true),
                            (!_ctx.moquiCall().guest)
                              ? (_openBlock(), _createBlock(_component_q_toggle, {
                                  key: 1,
                                  dense: "",
                                  dark: "",
                                  class: "m-call-my-watch q-ml-sm",
                                  "model-value": _ctx.call.captions.myWatch,
                                  label: _ctx.t('My camera and what I share too'),
                                  "onUpdate:modelValue": v => _ctx.moquiCall().allowWatch(v)
                                }, null, 8, ["model-value", "label", "onUpdate:modelValue"]))
                              : _createCommentVNode("", true)
                          ]))
                        : _createCommentVNode("", true),
                      (_ctx.call.captions.assistWith)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 2,
                            class: "m-call-assist-with text-caption"
                          }, [
                            _createVNode(_component_q_icon, {
                              name: "sym_o_graphic_eq",
                              class: "q-mr-xs"
                            }),
                            _createTextVNode(_toDisplayString(_ctx.moquiCall().assistWithText()), 1)
                          ]))
                        : _createCommentVNode("", true),
                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.call.looks, (one) => {
                        return (_openBlock(), _createElementBlock("div", {
                          key: one.id,
                          class: "m-call-look text-caption"
                        }, [
                          _createVNode(_component_q_icon, {
                            name: "sym_o_visibility",
                            class: "q-mr-xs"
                          }),
                          _createTextVNode(_toDisplayString(_ctx.moquiCall().lookText(one)), 1)
                        ]))
                      }), 128)),
                      (_ctx.call.captions.unavailable)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 3,
                            class: "text-caption text-warning"
                          }, [
                            _createVNode(_component_q_icon, {
                              name: "sym_o_warning",
                              class: "q-mr-xs"
                            }),
                            _createTextVNode(_toDisplayString(_ctx.t('Captions are unavailable')) + ": " + _toDisplayString(_ctx.call.captions.unavailable), 1)
                          ]))
                        : _createCommentVNode("", true),
                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.captionLines, (line) => {
                        return (_openBlock(), _createElementBlock("div", {
                          key: line.key,
                          class: "text-body2"
                        }, [
                          _createElementVNode("span", { class: "text-weight-bold" }, _toDisplayString(line.name) + ":", 1),
                          _createTextVNode(),
                          _createElementVNode("span", {
                            style: _normalizeStyle(line.gap ? 'opacity:.6' : '')
                          }, _toDisplayString(line.text), 5)
                        ]))
                      }), 128))
                    ]))
                  : _createCommentVNode("", true),
                (_ctx.inThis && !_ctx.compactLayout)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 24,
                      class: "row justify-center q-gutter-sm q-mt-sm"
                    }, [
                      (!_ctx.call.settings.pushToTalk)
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 0,
                            round: "",
                            unelevated: "",
                            color: _ctx.call.muted ? 'negative' : 'grey-8',
                            icon: _ctx.call.muted ? 'sym_o_mic_off' : 'sym_o_mic',
                            "aria-label": _ctx.t('Mute'),
                            onClick: $event => (_ctx.moquiCall().toggleMute())
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_tooltip, null, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.call.muted ? _ctx.t('Unmute') : _ctx.t('Mute')), 1)
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["color", "icon", "aria-label", "onClick"]))
                        : (_openBlock(), _createBlock(_component_q_btn, {
                            key: 1,
                            round: "",
                            unelevated: "",
                            color: _ctx.call.talking ? 'positive' : 'grey-8',
                            icon: _ctx.call.talking ? 'sym_o_mic' : 'sym_o_mic_off',
                            class: "m-call-talk",
                            "aria-label": _ctx.t('Hold to talk'),
                            "aria-pressed": _ctx.call.talking ? 'true' : 'false',
                            onPointerdown: _withModifiers($event => (_ctx.moquiCall().talkDown()), ["stop"]),
                            onPointerup: $event => (_ctx.moquiCall().talkUp()),
                            onPointercancel: $event => (_ctx.moquiCall().talkUp()),
                            onPointerleave: $event => (_ctx.moquiCall().talkUp()),
                            onContextmenu: _withModifiers(() => {}, ["prevent"]),
                            onClick: _withModifiers(() => {}, ["stop"])
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_tooltip, null, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.call.talkHint ? _ctx.t('You are speaking: hold Space or this button to talk') : _ctx.t('Hold to talk (Space)')), 1)
                                ]),
                                _: 1
                              }),
                              (_ctx.call.talkHint)
                                ? (_openBlock(), _createBlock(_component_q_badge, {
                                    key: 0,
                                    floating: "",
                                    color: "warning",
                                    rounded: "",
                                    class: "m-call-talk-hint"
                                  }))
                                : _createCommentVNode("", true)
                            ]),
                            _: 1
                          }, 8, ["color", "icon", "aria-label", "aria-pressed", "onPointerdown", "onPointerup", "onPointercancel", "onPointerleave", "onContextmenu", "onClick"])),
                      _createVNode(_component_q_btn, {
                        round: "",
                        unelevated: "",
                        color: _ctx.hasVideo ? 'grey-8' : 'negative',
                        icon: _ctx.hasVideo ? 'sym_o_videocam' : 'sym_o_videocam_off',
                        class: "m-call-video-toggle",
                        "aria-label": _ctx.hasVideo ? _ctx.t('Turn off video') : _ctx.t('Turn on video'),
                        onClick: $event => (_ctx.moquiCall().toggleVideo())
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_tooltip, null, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.hasVideo ? _ctx.t('Turn off video') : _ctx.t('Turn on video')), 1)
                            ]),
                            _: 1
                          })
                        ]),
                        _: 1
                      }, 8, ["color", "icon", "aria-label", "onClick"]),
                      _createVNode(_component_q_btn, {
                        round: "",
                        unelevated: "",
                        color: _ctx.call.hand ? 'warning' : 'grey-8',
                        icon: "sym_o_back_hand",
                        "aria-label": _ctx.t('Raise your hand'),
                        onClick: $event => (_ctx.moquiCall().toggleHand())
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_tooltip, null, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.call.hand ? _ctx.t('Lower your hand') : _ctx.t('Raise your hand')), 1)
                            ]),
                            _: 1
                          })
                        ]),
                        _: 1
                      }, 8, ["color", "aria-label", "onClick"]),
                      (_ctx.has('startCaptions') && (_ctx.call.captions.allowed || _ctx.call.captions.on))
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 2,
                            round: "",
                            unelevated: "",
                            color: _ctx.call.captions.on ? 'primary' : 'grey-8',
                            icon: "sym_o_closed_caption",
                            "aria-label": _ctx.call.captions.on ? _ctx.t('Turn off captions') : _ctx.t('Turn on captions'),
                            onClick: $event => (_ctx.moquiCall().toggleCaptions())
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_tooltip, null, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.call.captions.on ? _ctx.t('Turn off captions') : _ctx.t('Turn on captions')), 1)
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["color", "aria-label", "onClick"]))
                        : _createCommentVNode("", true),
                      (_ctx.isHost && _ctx.has('startCallAssist') && (_ctx.call.captions.assistAllowed || _ctx.call.captions.assist))
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 3,
                            round: "",
                            unelevated: "",
                            color: _ctx.call.captions.assist ? 'primary' : 'grey-8',
                            icon: "sym_o_assistant",
                            "aria-label": _ctx.call.captions.assist ? _ctx.t('Stop Assist listening') : _ctx.t('Let Assist listen'),
                            onClick: $event => (_ctx.call.captions.assist || !_ctx.call.captions.assistLiveAllowed ? _ctx.moquiCall().toggleAssist() : null)
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_tooltip, null, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.call.captions.assist ? _ctx.t('Stop Assist listening') : _ctx.t('Let Assist listen: you, and the members you choose, ask it by name')), 1)
                                ]),
                                _: 1
                              }),
                              (!_ctx.call.captions.assist && _ctx.call.captions.assistLiveAllowed)
                                ? (_openBlock(), _createBlock(_component_q_menu, { key: 0 }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_list, { class: "m-call-assist-how" }, {
                                        default: _withCtx(() => [
                                          _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                            clickable: "",
                                            onClick: $event => (_ctx.moquiCall().toggleAssist())
                                          }, {
                                            default: _withCtx(() => [
                                              _createVNode(_component_q_item_section, null, {
                                                default: _withCtx(() => [
                                                  _createVNode(_component_q_item_label, null, {
                                                    default: _withCtx(() => [
                                                      _createTextVNode(_toDisplayString(_ctx.t('Answer when called by name')), 1)
                                                    ]),
                                                    _: 1
                                                  }),
                                                  _createVNode(_component_q_item_label, { caption: "" }, {
                                                    default: _withCtx(() => [
                                                      _createTextVNode(_toDisplayString(_ctx.t('Each request begins with the name')), 1)
                                                    ]),
                                                    _: 1
                                                  })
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
                                            class: "m-call-assist-live",
                                            onClick: $event => (_ctx.moquiCall().toggleAssist(true))
                                          }, {
                                            default: _withCtx(() => [
                                              _createVNode(_component_q_item_section, null, {
                                                default: _withCtx(() => [
                                                  _createVNode(_component_q_item_label, null, {
                                                    default: _withCtx(() => [
                                                      _createTextVNode(_toDisplayString(_ctx.t('Talk with who calls it')), 1)
                                                    ]),
                                                    _: 1
                                                  }),
                                                  _createVNode(_component_q_item_label, { caption: "" }, {
                                                    default: _withCtx(() => [
                                                      _createTextVNode(_toDisplayString(_ctx.t('After the name it goes on listening to that person until they are quiet')), 1)
                                                    ]),
                                                    _: 1
                                                  })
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
                                  }))
                                : _createCommentVNode("", true)
                            ]),
                            _: 1
                          }, 8, ["color", "aria-label", "onClick"]))
                        : _createCommentVNode("", true),
                      (_ctx.isHost && _ctx.has('setAssistLook') && _ctx.call.captions.assist)
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 4,
                            round: "",
                            unelevated: "",
                            color: _ctx.call.captions.assistLook ? 'primary' : 'grey-8',
                            icon: _ctx.call.captions.assistLook ? 'sym_o_visibility' : 'sym_o_visibility_off',
                            class: "m-call-assist-look",
                            "aria-label": _ctx.t('Let Assist look at shared screens'),
                            "aria-pressed": _ctx.call.captions.assistLook ? 'true' : 'false',
                            onClick: $event => (_ctx.moquiCall().toggleAssistLook())
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_tooltip, { "max-width": "20rem" }, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.call.captions.assistLook ? _ctx.t('Stop Assist looking at shared screens') : _ctx.t('Let Assist look at a shared screen when someone asks it about what is shown: one picture each time, never a watch. Who shares can turn it off.')), 1)
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["color", "icon", "aria-label", "aria-pressed", "onClick"]))
                        : _createCommentVNode("", true),
                      (_ctx.isHost && _ctx.has('setAssistWatch') && _ctx.call.captions.assist && _ctx.call.captions.assistLive && (_ctx.call.captions.assistWatchAllowed || _ctx.call.captions.assistWatch))
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 5,
                            round: "",
                            unelevated: "",
                            color: _ctx.call.captions.assistWatch ? 'primary' : 'grey-8',
                            icon: "sym_o_smart_display",
                            class: "m-call-assist-watch",
                            "aria-label": _ctx.t('Let Assist watch'),
                            "aria-pressed": _ctx.call.captions.assistWatch ? 'true' : 'false',
                            onClick: $event => (_ctx.moquiCall().toggleAssistWatch())
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_tooltip, { "max-width": "20rem" }, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.call.captions.assistWatch ? _ctx.t('Stop Assist watching') : _ctx.t('Let Assist watch while it talks with someone: the shared screen, else the camera of who speaks. Everyone is told, and each person can refuse.')), 1)
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["color", "aria-label", "aria-pressed", "onClick"]))
                        : _createCommentVNode("", true),
                      (_ctx.isHost && _ctx.has('startCallTranscript') && (_ctx.call.captions.transcriptAllowed || _ctx.call.captions.transcript))
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 6,
                            round: "",
                            unelevated: "",
                            color: _ctx.call.captions.transcript ? 'primary' : 'grey-8',
                            icon: "sym_o_description",
                            class: "m-call-transcript",
                            "aria-label": _ctx.t('Transcript')
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_tooltip, null, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.t('Transcript')), 1)
                                ]),
                                _: 1
                              }),
                              _createVNode(_component_q_menu, null, {
                                default: _withCtx(() => [
                                  _createElementVNode("div", {
                                    class: "column q-pa-sm",
                                    style: {"min-width":"240px"}
                                  }, [
                                    _createVNode(_component_q_toggle, {
                                      "model-value": !!_ctx.call.captions.transcript,
                                      label: _ctx.t('Keep a transcript'),
                                      class: "m-call-transcript-keep",
                                      "onUpdate:modelValue": $event => (_ctx.moquiCall().toggleTranscript())
                                    }, null, 8, ["model-value", "label", "onUpdate:modelValue"]),
                                    _createElementVNode("div", { class: "text-caption m-muted q-mb-xs" }, _toDisplayString(_ctx.t('Everyone in the call is told the hosts keep it.')), 1),
                                    (_ctx.has('saveTranscript'))
                                      ? _withDirectives((_openBlock(), _createBlock(_component_q_btn, {
                                          key: 0,
                                          flat: "",
                                          "no-caps": "",
                                          align: "left",
                                          icon: "sym_o_save",
                                          label: _ctx.t('Save the transcript'),
                                          onClick: $event => (_ctx.transcriptSave = true)
                                        }, null, 8, ["label", "onClick"])), [
                                          [_directive_close_popup]
                                        ])
                                      : _createCommentVNode("", true)
                                  ])
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["color", "aria-label"]))
                        : _createCommentVNode("", true),
                      (_ctx.isHost && _ctx.has('saveTranscript'))
                        ? (_openBlock(), _createBlock(_component_m_transcript_save, {
                            key: 7,
                            modelValue: _ctx.transcriptSave,
                            "onUpdate:modelValue": $event => ((_ctx.transcriptSave) = $event),
                            source: {callSessionId: _ctx.callSessionId},
                            request: _ctx.transcriptRequest
                          }, null, 8, ["modelValue", "onUpdate:modelValue", "source", "request"]))
                        : _createCommentVNode("", true),
                      _createVNode(_component_q_btn, {
                        round: "",
                        unelevated: "",
                        color: "grey-8",
                        icon: "sym_o_add_reaction",
                        "aria-label": _ctx.t('React')
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_menu, null, {
                            default: _withCtx(() => [
                              _createElementVNode("div", { class: "row q-pa-xs" }, [
                                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.reactions, (emoji) => {
                                  return _withDirectives((_openBlock(), _createBlock(_component_q_btn, {
                                    key: emoji,
                                    flat: "",
                                    dense: "",
                                    size: "lg",
                                    onClick: $event => (_ctx.moquiCall().sendReaction(emoji))
                                  }, {
                                    default: _withCtx(() => [
                                      _createTextVNode(_toDisplayString(emoji), 1)
                                    ]),
                                    _: 2
                                  }, 1032, ["onClick"])), [
                                    [_directive_close_popup]
                                  ])
                                }), 128))
                              ])
                            ]),
                            _: 1
                          })
                        ]),
                        _: 1
                      }, 8, ["aria-label"]),
                      _createVNode(_component_q_btn, {
                        round: "",
                        unelevated: "",
                        color: "grey-8",
                        icon: _ctx.call.layout === 'speaker' ? 'sym_o_grid_view' : 'sym_o_person',
                        "aria-label": _ctx.call.layout === 'speaker' ? _ctx.t('Grid view') : _ctx.t('Speaker view'),
                        onClick: $event => (_ctx.moquiCall().setLayout(_ctx.call.layout === 'speaker' ? 'grid' : 'speaker'))
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_tooltip, null, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.call.layout === 'speaker' ? _ctx.t('Grid view') : _ctx.t('Speaker view')), 1)
                            ]),
                            _: 1
                          })
                        ]),
                        _: 1
                      }, 8, ["icon", "aria-label", "onClick"]),
                      _createVNode(_component_q_btn, {
                        round: "",
                        unelevated: "",
                        color: "grey-8",
                        icon: "sym_o_group",
                        "aria-label": _ctx.t('Participants'),
                        onClick: $event => (_ctx.call.participantsOpen = !_ctx.call.participantsOpen)
                      }, {
                        default: _withCtx(() => [
                          (_ctx.raisedCount)
                            ? (_openBlock(), _createBlock(_component_q_badge, {
                                key: 0,
                                color: "warning",
                                floating: ""
                              }, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.raisedCount), 1)
                                ]),
                                _: 1
                              }))
                            : _createCommentVNode("", true),
                          _createVNode(_component_q_tooltip, null, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.t('Participants')), 1)
                            ]),
                            _: 1
                          })
                        ]),
                        _: 1
                      }, 8, ["aria-label", "onClick"]),
                      (_ctx.canRecord && !_ctx.recording)
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 8,
                            round: "",
                            unelevated: "",
                            color: "grey-8",
                            icon: "sym_o_radio_button_checked",
                            "aria-label": _ctx.t('Record'),
                            onClick: $event => (_ctx.recAction('startRecording'))
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_tooltip, null, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.t('Record the call')), 1)
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["aria-label", "onClick"]))
                        : _createCommentVNode("", true),
                      (_ctx.canRecord && _ctx.recording)
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 9,
                            round: "",
                            unelevated: "",
                            color: "negative",
                            icon: "sym_o_radio_button_checked",
                            "aria-label": _ctx.t('Recording')
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_tooltip, null, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.recordingText), 1)
                                ]),
                                _: 1
                              }),
                              _createVNode(_component_q_menu, null, {
                                default: _withCtx(() => [
                                  _createElementVNode("div", { class: "column q-pa-xs" }, [
                                    (_ctx.recording.state === 'recording')
                                      ? _withDirectives((_openBlock(), _createBlock(_component_q_btn, {
                                          key: 0,
                                          flat: "",
                                          "no-caps": "",
                                          align: "left",
                                          icon: "sym_o_pause",
                                          label: _ctx.t('Pause recording'),
                                          onClick: $event => (_ctx.recAction('pauseRecording'))
                                        }, null, 8, ["label", "onClick"])), [
                                          [_directive_close_popup]
                                        ])
                                      : _createCommentVNode("", true),
                                    (_ctx.recording.state === 'paused' && _ctx.recording.pauseReason === 'user')
                                      ? _withDirectives((_openBlock(), _createBlock(_component_q_btn, {
                                          key: 1,
                                          flat: "",
                                          "no-caps": "",
                                          align: "left",
                                          icon: "sym_o_play_arrow",
                                          label: _ctx.t('Resume recording'),
                                          onClick: $event => (_ctx.recAction('resumeRecording'))
                                        }, null, 8, ["label", "onClick"])), [
                                          [_directive_close_popup]
                                        ])
                                      : _createCommentVNode("", true),
                                    _withDirectives(_createVNode(_component_q_btn, {
                                      flat: "",
                                      "no-caps": "",
                                      align: "left",
                                      color: "negative",
                                      icon: "sym_o_stop",
                                      label: _ctx.t('Stop recording'),
                                      onClick: $event => (_ctx.recAction('stopRecording'))
                                    }, null, 8, ["label", "onClick"]), [
                                      [_directive_close_popup]
                                    ])
                                  ])
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["aria-label"]))
                        : _createCommentVNode("", true),
                      (_ctx.hasPhone)
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 10,
                            round: "",
                            unelevated: "",
                            color: "grey-8",
                            icon: "sym_o_dialpad",
                            "aria-label": _ctx.t('Keypad')
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_tooltip, null, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.t('Keypad')), 1)
                                ]),
                                _: 1
                              }),
                              _createVNode(_component_q_menu, null, {
                                default: _withCtx(() => [
                                  _createElementVNode("div", {
                                    class: "q-pa-sm",
                                    style: {"display":"grid","grid-template-columns":"repeat(3,48px)","gap":"4px"}
                                  }, [
                                    (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.keys, (key) => {
                                      return (_openBlock(), _createBlock(_component_q_btn, {
                                        key: key,
                                        outline: "",
                                        dense: "",
                                        size: "lg",
                                        onClick: $event => (_ctx.dtmf(key))
                                      }, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(key), 1)
                                        ]),
                                        _: 2
                                      }, 1032, ["onClick"]))
                                    }), 128))
                                  ])
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["aria-label"]))
                        : _createCommentVNode("", true),
                      (_ctx.inThis && _ctx.known && _ctx.known.status !== 'ended')
                        ? (_openBlock(), _createBlock(_component_m_call_actions, {
                            key: 11,
                            view: _ctx.known
                          }, null, 8, ["view"]))
                        : _createCommentVNode("", true),
                      _createVNode(_component_q_btn, {
                        round: "",
                        unelevated: "",
                        color: "negative",
                        icon: "sym_o_call_end",
                        "aria-label": _ctx.t('Leave'),
                        onClick: _ctx.leave
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_tooltip, null, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.t('Leave')), 1)
                            ]),
                            _: 1
                          })
                        ]),
                        _: 1
                      }, 8, ["aria-label", "onClick"]),
                      (_ctx.isHost && _ctx.has('endCall') && _ctx.known && _ctx.known.kind !== 'direct')
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 12,
                            flat: "",
                            "no-caps": "",
                            color: "negative",
                            label: _ctx.t('End for everyone'),
                            onClick: _ctx.endForAll
                          }, null, 8, ["label", "onClick"]))
                        : _createCommentVNode("", true),
                      (_ctx.known)
                        ? (_openBlock(), _createBlock(_component_m_ext_actions, {
                            key: 13,
                            slot: "call-actions",
                            path: _ctx.extPath,
                            item: _ctx.extItem
                          }, null, 8, ["path", "item"]))
                        : _createCommentVNode("", true)
                    ]))
                  : _createCommentVNode("", true),
                (_ctx.inThis && !_ctx.compactLayout && _ctx.call.participantsOpen && _ctx.known)
                  ? (_openBlock(), _createBlock(_component_q_list, {
                      key: 25,
                      bordered: "",
                      separator: "",
                      dense: "",
                      class: "rounded-borders q-mt-sm"
                    }, {
                      default: _withCtx(() => [
                        (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.peopleRows(_ctx.known), ({p, name, first, key, leg}) => {
                          return (_openBlock(), _createBlock(_component_q_item, { key: key }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_item_section, { avatar: "" }, {
                                default: _withCtx(() => [
                                  _createVNode(_component_m_avatar, {
                                    name: p.displayName,
                                    "user-id": p.userId || undefined,
                                    size: "28px"
                                  }, null, 8, ["name", "user-id"])
                                ]),
                                _: 2
                              }, 1024),
                              _createVNode(_component_q_item_section, null, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_item_label, null, {
                                    default: _withCtx(() => [
                                      _createTextVNode(_toDisplayString(name), 1),
                                      (p.role === 'host')
                                        ? (_openBlock(), _createElementBlock("span", {
                                            key: 0,
                                            class: "text-caption m-muted"
                                          }, " · " + _toDisplayString(_ctx.t('host')), 1))
                                        : _createCommentVNode("", true)
                                    ]),
                                    _: 2
                                  }, 1024),
                                  _createVNode(_component_q_item_label, { caption: "" }, {
                                    default: _withCtx(() => [
                                      _createTextVNode(_toDisplayString(p.inCall ? _ctx.t('In the call') : p.ringing ? _ctx.t('Ringing') : _ctx.t('Not in the call')), 1),
                                      (_ctx.keyText({p, leg}))
                                        ? (_openBlock(), _createElementBlock("span", {
                                            key: 0,
                                            class: "m-call-key-state"
                                          }, [
                                            _createTextVNode(" · "),
                                            _createVNode(_component_q_icon, {
                                              name: "sym_o_key",
                                              size: "14px"
                                            }),
                                            _createTextVNode(" " + _toDisplayString(_ctx.keyText({p, leg})), 1)
                                          ]))
                                        : _createCommentVNode("", true)
                                    ]),
                                    _: 2
                                  }, 1024)
                                ]),
                                _: 2
                              }, 1024),
                              _createVNode(_component_q_item_section, {
                                side: "",
                                class: "row no-wrap items-center"
                              }, {
                                default: _withCtx(() => [
                                  (_ctx.handOf({p, leg}))
                                    ? (_openBlock(), _createBlock(_component_q_icon, {
                                        key: 0,
                                        name: "sym_o_back_hand",
                                        color: "warning"
                                      }))
                                    : _createCommentVNode("", true),
                                  (first && _ctx.canDirectAssist(p))
                                    ? (_openBlock(), _createBlock(_component_q_btn, {
                                        key: 1,
                                        flat: "",
                                        dense: "",
                                        round: "",
                                        size: "sm",
                                        icon: "sym_o_record_voice_over",
                                        color: p.assistDirector ? 'primary' : 'grey-6',
                                        "aria-pressed": p.assistDirector ? 'true' : 'false',
                                        "aria-label": _ctx.t('May ask Assist'),
                                        onClick: $event => (_ctx.toggleDirector(p))
                                      }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_tooltip, null, {
                                            default: _withCtx(() => [
                                              _createTextVNode(_toDisplayString(p.assistDirector ? _ctx.t('May ask Assist: click to stop') : _ctx.t('Let them ask Assist')), 1)
                                            ]),
                                            _: 2
                                          }, 1024)
                                        ]),
                                        _: 2
                                      }, 1032, ["color", "aria-pressed", "aria-label", "onClick"]))
                                    : _createCommentVNode("", true),
                                  (first && _ctx.isHost && _ctx.has('removeParticipant') && p.userId !== _ctx.moquiCallMe() && p.admission === 'admitted')
                                    ? (_openBlock(), _createBlock(_component_q_btn, {
                                        key: 2,
                                        flat: "",
                                        dense: "",
                                        round: "",
                                        size: "sm",
                                        icon: "sym_o_person_remove",
                                        "aria-label": _ctx.t('Remove from the call'),
                                        onClick: $event => (_ctx.remove(p))
                                      }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_tooltip, null, {
                                            default: _withCtx(() => [
                                              _createTextVNode(_toDisplayString(_ctx.t('Remove from the call')), 1)
                                            ]),
                                            _: 1
                                          })
                                        ]),
                                        _: 1
                                      }, 8, ["aria-label", "onClick"]))
                                    : _createCommentVNode("", true)
                                ]),
                                _: 2
                              }, 1024)
                            ]),
                            _: 2
                          }, 1024))
                        }), 128))
                      ]),
                      _: 1
                    }))
                  : _createCommentVNode("", true)
              ], 6))
            }
        } },
        "m-call-actions": { hash: "54b6979c", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, createVNode: _createVNode, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, resolveDirective: _resolveDirective, withDirectives: _withDirectives, createElementVNode: _createElementVNode, createElementBlock: _createElementBlock } = Vue

            return function render(_ctx, _cache) {
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_menu = _resolveComponent("q-menu")
              const _component_q_banner = _resolveComponent("q-banner")
              const _component_q_card_section = _resolveComponent("q-card-section")
              const _component_q_select = _resolveComponent("q-select")
              const _component_q_btn_toggle = _resolveComponent("q-btn-toggle")
              const _component_q_input = _resolveComponent("q-input")
              const _component_q_option_group = _resolveComponent("q-option-group")
              const _component_q_card_actions = _resolveComponent("q-card-actions")
              const _component_q_card = _resolveComponent("q-card")
              const _component_q_dialog = _resolveComponent("q-dialog")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_openBlock(), _createElementBlock("span", { class: "m-call-actions" }, [
                (_ctx.hasPhone && _ctx.has('holdCall'))
                  ? (_openBlock(), _createBlock(_component_q_btn, {
                      key: 0,
                      round: "",
                      unelevated: "",
                      color: _ctx.held ? 'warning' : 'grey-8',
                      icon: _ctx.held ? 'sym_o_play_arrow' : 'sym_o_pause',
                      disable: _ctx.busy,
                      "aria-label": _ctx.held ? _ctx.t('Resume') : _ctx.t('Hold'),
                      onClick: _ctx.hold,
                      class: "q-ml-xs"
                    }, {
                      default: _withCtx(() => [
                        _createVNode(_component_q_tooltip, null, {
                          default: _withCtx(() => [
                            _createTextVNode(_toDisplayString(_ctx.held ? _ctx.t('Take off hold') : _ctx.t('Put on hold')), 1)
                          ]),
                          _: 1
                        })
                      ]),
                      _: 1
                    }, 8, ["color", "icon", "disable", "aria-label", "onClick"]))
                  : _createCommentVNode("", true),
                (_ctx.hasMore)
                  ? (_openBlock(), _createBlock(_component_q_btn, {
                      key: 1,
                      round: "",
                      unelevated: "",
                      color: "grey-8",
                      icon: "sym_o_more_horiz",
                      "aria-label": _ctx.t('More call actions'),
                      class: "q-ml-xs"
                    }, {
                      default: _withCtx(() => [
                        _createVNode(_component_q_menu, null, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_list, {
                              dense: "",
                              style: {"min-width":"220px"}
                            }, {
                              default: _withCtx(() => [
                                (_ctx.canTransfer)
                                  ? _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                      key: 0,
                                      clickable: "",
                                      onClick: $event => (_ctx.open('transfer'))
                                    }, {
                                      default: _withCtx(() => [
                                        _createVNode(_component_q_item_section, { avatar: "" }, {
                                          default: _withCtx(() => [
                                            _createVNode(_component_q_icon, { name: "sym_o_phone_forwarded" })
                                          ]),
                                          _: 1
                                        }),
                                        _createVNode(_component_q_item_section, null, {
                                          default: _withCtx(() => [
                                            _createTextVNode(_toDisplayString(_ctx.t('Transfer')), 1)
                                          ]),
                                          _: 1
                                        })
                                      ]),
                                      _: 1
                                    }, 8, ["onClick"])), [
                                      [_directive_close_popup]
                                    ])
                                  : _createCommentVNode("", true),
                                (_ctx.has('addParticipant'))
                                  ? _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                      key: 1,
                                      clickable: "",
                                      onClick: $event => (_ctx.open('add'))
                                    }, {
                                      default: _withCtx(() => [
                                        _createVNode(_component_q_item_section, { avatar: "" }, {
                                          default: _withCtx(() => [
                                            _createVNode(_component_q_icon, { name: "sym_o_person_add" })
                                          ]),
                                          _: 1
                                        }),
                                        _createVNode(_component_q_item_section, null, {
                                          default: _withCtx(() => [
                                            _createTextVNode(_toDisplayString(_ctx.t('Add a participant')), 1)
                                          ]),
                                          _: 1
                                        })
                                      ]),
                                      _: 1
                                    }, 8, ["onClick"])), [
                                      [_directive_close_popup]
                                    ])
                                  : _createCommentVNode("", true),
                                (_ctx.canMerge)
                                  ? _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                      key: 2,
                                      clickable: "",
                                      onClick: $event => (_ctx.open('merge'))
                                    }, {
                                      default: _withCtx(() => [
                                        _createVNode(_component_q_item_section, { avatar: "" }, {
                                          default: _withCtx(() => [
                                            _createVNode(_component_q_icon, { name: "sym_o_call_merge" })
                                          ]),
                                          _: 1
                                        }),
                                        _createVNode(_component_q_item_section, null, {
                                          default: _withCtx(() => [
                                            _createTextVNode(_toDisplayString(_ctx.t('Merge another call')), 1)
                                          ]),
                                          _: 1
                                        })
                                      ]),
                                      _: 1
                                    }, 8, ["onClick"])), [
                                      [_directive_close_popup]
                                    ])
                                  : _createCommentVNode("", true),
                                (_ctx.canMeet)
                                  ? _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                      key: 3,
                                      clickable: "",
                                      onClick: _ctx.meeting
                                    }, {
                                      default: _withCtx(() => [
                                        _createVNode(_component_q_item_section, { avatar: "" }, {
                                          default: _withCtx(() => [
                                            _createVNode(_component_q_icon, { name: "sym_o_groups" })
                                          ]),
                                          _: 1
                                        }),
                                        _createVNode(_component_q_item_section, null, {
                                          default: _withCtx(() => [
                                            _createTextVNode(_toDisplayString(_ctx.t('Make it a meeting')), 1)
                                          ]),
                                          _: 1
                                        })
                                      ]),
                                      _: 1
                                    }, 8, ["onClick"])), [
                                      [_directive_close_popup]
                                    ])
                                  : _createCommentVNode("", true),
                                (_ctx.canAddPresenter)
                                  ? _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                      key: 4,
                                      clickable: "",
                                      class: "m-call-add-presenter",
                                      onClick: $event => (_ctx.state.presenterDialog = true)
                                    }, {
                                      default: _withCtx(() => [
                                        _createVNode(_component_q_item_section, { avatar: "" }, {
                                          default: _withCtx(() => [
                                            _createVNode(_component_q_icon, { name: "sym_o_smart_toy" })
                                          ]),
                                          _: 1
                                        }),
                                        _createVNode(_component_q_item_section, null, {
                                          default: _withCtx(() => [
                                            _createTextVNode(_toDisplayString(_ctx.t('Add Assist presenter')), 1)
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
                    }, 8, ["aria-label"]))
                  : _createCommentVNode("", true),
                (_ctx.myConsult)
                  ? (_openBlock(), _createBlock(_component_q_banner, {
                      key: 2,
                      dense: "",
                      rounded: "",
                      class: "m-tonal q-mt-sm"
                    }, {
                      avatar: _withCtx(() => [
                        _createVNode(_component_q_icon, { name: "sym_o_phone_forwarded" })
                      ]),
                      action: _withCtx(() => [
                        _createVNode(_component_q_btn, {
                          flat: "",
                          "no-caps": "",
                          color: "positive",
                          label: _ctx.t('Complete transfer'),
                          onClick: $event => (_ctx.finish(true))
                        }, null, 8, ["label", "onClick"]),
                        _createVNode(_component_q_btn, {
                          flat: "",
                          "no-caps": "",
                          color: "negative",
                          label: _ctx.t('Cancel transfer'),
                          onClick: $event => (_ctx.finish(false))
                        }, null, 8, ["label", "onClick"])
                      ]),
                      default: _withCtx(() => [
                        _createTextVNode(_toDisplayString(_ctx.t('Transferring to')) + " " + _toDisplayString(_ctx.myConsult.targetName) + ": " + _toDisplayString(_ctx.t('the caller is on hold')), 1)
                      ]),
                      _: 1
                    }))
                  : _createCommentVNode("", true),
                _createVNode(_component_q_dialog, {
                  "model-value": !!_ctx.dialog,
                  "onUpdate:modelValue": v => { if (!v) _ctx.dialog = null }
                }, {
                  default: _withCtx(() => [
                    _createVNode(_component_q_card, { style: {"min-width":"360px"} }, {
                      default: _withCtx(() => [
                        _createVNode(_component_q_card_section, { class: "text-h6" }, {
                          default: _withCtx(() => [
                            _createTextVNode(_toDisplayString(_ctx.dialog === 'transfer' ? _ctx.t('Transfer the call') : _ctx.dialog === 'add' ? _ctx.t('Add a participant') : _ctx.t('Merge another call into this one')), 1)
                          ]),
                          _: 1
                        }),
                        (_ctx.dialog === 'merge')
                          ? (_openBlock(), _createBlock(_component_q_card_section, { key: 0 }, {
                              default: _withCtx(() => [
                                _createVNode(_component_q_select, {
                                  dense: "",
                                  outlined: "",
                                  "emit-value": "",
                                  "map-options": "",
                                  modelValue: _ctx.otherId,
                                  "onUpdate:modelValue": $event => ((_ctx.otherId) = $event),
                                  options: _ctx.otherCalls,
                                  label: _ctx.t('Call')
                                }, null, 8, ["modelValue", "onUpdate:modelValue", "options", "label"]),
                                _createElementVNode("div", { class: "text-caption m-muted q-mt-sm" }, _toDisplayString(_ctx.t('The calls become one meeting.')), 1)
                              ]),
                              _: 1
                            }))
                          : (_openBlock(), _createBlock(_component_q_card_section, {
                              key: 1,
                              class: "q-gutter-sm"
                            }, {
                              default: _withCtx(() => [
                                _createVNode(_component_q_btn_toggle, {
                                  modelValue: _ctx.targetType,
                                  "onUpdate:modelValue": $event => ((_ctx.targetType) = $event),
                                  "no-caps": "",
                                  dense: "",
                                  unelevated: "",
                                  "toggle-color": "primary",
                                  options: _ctx.dialog === 'transfer' ? [{label: _ctx.t('Person'), value: 'user'}, {label: _ctx.t('Number'), value: 'number'}, {label: _ctx.t('Queue'), value: 'queue'}] : _ctx.view.e2ee ? [{label: _ctx.t('Person'), value: 'user'}] : [{label: _ctx.t('Person'), value: 'user'}, {label: _ctx.t('Number'), value: 'number'}]
                                }, null, 8, ["modelValue", "onUpdate:modelValue", "options"]),
                                (_ctx.targetType === 'user')
                                  ? (_openBlock(), _createBlock(_component_q_select, {
                                      key: 0,
                                      dense: "",
                                      outlined: "",
                                      "use-input": "",
                                      "emit-value": "",
                                      "map-options": "",
                                      modelValue: _ctx.userId,
                                      "onUpdate:modelValue": $event => ((_ctx.userId) = $event),
                                      options: _ctx.userOptions,
                                      onFilter: _ctx.searchUsers,
                                      label: _ctx.t('Who')
                                    }, null, 8, ["modelValue", "onUpdate:modelValue", "options", "onFilter", "label"]))
                                  : _createCommentVNode("", true),
                                (_ctx.targetType === 'number')
                                  ? (_openBlock(), _createBlock(_component_q_input, {
                                      key: 1,
                                      dense: "",
                                      outlined: "",
                                      modelValue: _ctx.number,
                                      "onUpdate:modelValue": $event => ((_ctx.number) = $event),
                                      label: _ctx.t('Number'),
                                      type: "tel"
                                    }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]))
                                  : _createCommentVNode("", true),
                                (_ctx.targetType === 'queue')
                                  ? (_openBlock(), _createBlock(_component_q_select, {
                                      key: 2,
                                      dense: "",
                                      outlined: "",
                                      "emit-value": "",
                                      "map-options": "",
                                      modelValue: _ctx.queueId,
                                      "onUpdate:modelValue": $event => ((_ctx.queueId) = $event),
                                      options: _ctx.queueOptions,
                                      label: _ctx.t('Queue')
                                    }, null, 8, ["modelValue", "onUpdate:modelValue", "options", "label"]))
                                  : _createCommentVNode("", true),
                                (_ctx.dialog === 'transfer' && _ctx.targetType !== 'queue')
                                  ? (_openBlock(), _createBlock(_component_q_option_group, {
                                      key: 3,
                                      modelValue: _ctx.mode,
                                      "onUpdate:modelValue": $event => ((_ctx.mode) = $event),
                                      inline: "",
                                      dense: "",
                                      options: [{label: _ctx.t('Now (blind)'), value: 'blind'}, {label: _ctx.t('Talk to them first'), value: 'attended'}]
                                    }, null, 8, ["modelValue", "onUpdate:modelValue", "options"]))
                                  : _createCommentVNode("", true)
                              ]),
                              _: 1
                            })),
                        _createVNode(_component_q_card_actions, { align: "right" }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_btn, {
                              flat: "",
                              "no-caps": "",
                              label: _ctx.t('Cancel'),
                              onClick: $event => (_ctx.dialog = null)
                            }, null, 8, ["label", "onClick"]),
                            _createVNode(_component_q_btn, {
                              unelevated: "",
                              "no-caps": "",
                              color: "primary",
                              disable: !_ctx.canSend || _ctx.busy,
                              label: _ctx.dialog === 'transfer' ? _ctx.t('Transfer') : _ctx.dialog === 'add' ? _ctx.t('Add') : _ctx.t('Merge'),
                              onClick: _ctx.send
                            }, null, 8, ["disable", "label", "onClick"])
                          ]),
                          _: 1
                        })
                      ]),
                      _: 1
                    })
                  ]),
                  _: 1
                }, 8, ["model-value", "onUpdate:modelValue"])
              ]))
            }
        } },
        "m-call-agent-face": { hash: "7a50df34", make: function (Vue) {
            const { openBlock: _openBlock, createElementBlock: _createElementBlock } = Vue

            return function render(_ctx, _cache) {
              return (_openBlock(), _createElementBlock("div", {
                ref: "el",
                class: "m-call-agent-face relative-position"
              }, null, 512))
            }
        } },
        "m-call-audio": { hash: "ea53b625", make: function (Vue) {
            const { openBlock: _openBlock, createElementBlock: _createElementBlock } = Vue

            return function render(_ctx, _cache) {
              return (_openBlock(), _createElementBlock("audio", {
                ref: "audio",
                autoplay: ""
              }, null, 512))
            }
        } },
        "m-call-compact": { hash: "eef5c0e6", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, createVNode: _createVNode, createElementVNode: _createElementVNode, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, vShow: _vShow, withDirectives: _withDirectives, normalizeClass: _normalizeClass, normalizeStyle: _normalizeStyle, createElementBlock: _createElementBlock, renderList: _renderList, Fragment: _Fragment, withModifiers: _withModifiers, resolveDirective: _resolveDirective } = Vue

            return function render(_ctx, _cache) {
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_m_call_network = _resolveComponent("m-call-network")
              const _component_m_call_actions = _resolveComponent("m-call-actions")
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_banner = _resolveComponent("q-banner")
              const _component_q_chip = _resolveComponent("q-chip")
              const _component_m_call_presentation = _resolveComponent("m-call-presentation")
              const _component_m_call_video = _resolveComponent("m-call-video")
              const _component_m_call_agent_face = _resolveComponent("m-call-agent-face")
              const _component_m_avatar = _resolveComponent("m-avatar")
              const _component_q_toggle = _resolveComponent("q-toggle")
              const _component_q_badge = _resolveComponent("q-badge")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_menu = _resolveComponent("q-menu")
              const _component_q_item_label = _resolveComponent("q-item-label")
              const _component_m_ext_actions = _resolveComponent("m-ext-actions")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_openBlock(), _createElementBlock("div", {
                class: _normalizeClass(["m-call-compact column no-wrap", {'is-float': _ctx.float}]),
                "data-call-keys": "",
                style: _normalizeStyle(_ctx.float ? '' : _ctx.panel ? 'min-height:calc(100vh - 140px - var(--m-foot, 0px))' : 'min-height:calc(100vh - 16px - var(--m-foot, 0px))')
              }, [
                _withDirectives(_createElementVNode("div", { class: "row items-center no-wrap q-mb-xs" }, [
                  _createVNode(_component_q_btn, {
                    flat: "",
                    round: "",
                    dense: "",
                    icon: _ctx.panel ? 'sym_o_open_in_full' : 'sym_o_keyboard_arrow_down',
                    class: "m-call-minimize",
                    "aria-label": _ctx.panel ? _ctx.t('Open the call full size') : _ctx.t('Minimize the call'),
                    onClick: $event => (_ctx.panel ? _ctx.moquiCall().open(_ctx.view.callSessionId) : _ctx.moquiCall().minimize())
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_tooltip, null, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.panel ? _ctx.t('Open the call full size') : _ctx.t('Minimize the call')), 1)
                        ]),
                        _: 1
                      })
                    ]),
                    _: 1
                  }, 8, ["icon", "aria-label", "onClick"]),
                  _createElementVNode("div", {
                    class: "col q-ml-xs",
                    style: {"min-width":"0"}
                  }, [
                    _createElementVNode("div", { class: "text-subtitle1 text-weight-medium ellipsis" }, _toDisplayString(_ctx.title), 1),
                    _createElementVNode("div", { class: "text-caption ellipsis m-call-status" }, _toDisplayString(_ctx.statusText), 1)
                  ]),
                  _createVNode(_component_m_call_network),
                  _createVNode(_component_q_btn, {
                    flat: "",
                    round: "",
                    dense: "",
                    icon: "sym_o_picture_in_picture_alt",
                    class: "m-call-pip",
                    "aria-label": _ctx.t('Picture in picture'),
                    onClick: $event => (_ctx.moquiCall().openPip())
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_tooltip, null, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.canPip ? _ctx.t('Picture in picture') : _ctx.t('A small call window')), 1)
                        ]),
                        _: 1
                      })
                    ]),
                    _: 1
                  }, 8, ["aria-label", "onClick"]),
                  (_ctx.view.status !== 'ended')
                    ? (_openBlock(), _createBlock(_component_m_call_actions, {
                        key: 0,
                        ref: "actions",
                        view: _ctx.view
                      }, null, 8, ["view"]))
                    : _createCommentVNode("", true),
                  (_ctx.panel)
                    ? (_openBlock(), _createBlock(_component_q_btn, {
                        key: 1,
                        flat: "",
                        round: "",
                        dense: "",
                        icon: "sym_o_close",
                        "aria-label": _ctx.t('Close the panel'),
                        onClick: $event => (_ctx.moquiCall().closePanel())
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_tooltip, null, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.t('Close the panel')), 1)
                            ]),
                            _: 1
                          })
                        ]),
                        _: 1
                      }, 8, ["aria-label", "onClick"]))
                    : _createCommentVNode("", true)
                ], 512), [
                  [_vShow, !_ctx.call.hostPip]
                ]),
                (_ctx.call.held && !_ctx.call.hostPip)
                  ? (_openBlock(), _createBlock(_component_q_banner, {
                      key: 0,
                      dense: "",
                      rounded: "",
                      class: "m-tonal q-mb-xs m-call-held-here"
                    }, {
                      avatar: _withCtx(() => [
                        _createVNode(_component_q_icon, {
                          name: "sym_o_phone_paused",
                          color: "warning"
                        })
                      ]),
                      action: _withCtx(() => [
                        _createVNode(_component_q_btn, {
                          flat: "",
                          "no-caps": "",
                          color: "primary",
                          label: _ctx.t('Swap'),
                          onClick: $event => (_ctx.moquiCall().resume())
                        }, null, 8, ["label", "onClick"]),
                        _createVNode(_component_q_btn, {
                          flat: "",
                          "no-caps": "",
                          color: "negative",
                          label: _ctx.t('Leave'),
                          onClick: $event => (_ctx.moquiCall().leaveHeld())
                        }, null, 8, ["label", "onClick"])
                      ]),
                      default: _withCtx(() => [
                        _createTextVNode(_toDisplayString(_ctx.t('On hold')) + ": " + _toDisplayString(_ctx.call.held.name || _ctx.t('Call')), 1)
                      ]),
                      _: 1
                    }))
                  : _createCommentVNode("", true),
                _withDirectives(_createElementVNode("div", { class: "row q-mb-xs" }, [
                  _createVNode(_component_q_chip, {
                    dense: "",
                    square: "",
                    icon: _ctx.label.icon,
                    class: _normalizeClass(["m-call-encryption m-tonal", _ctx.label.lock ? 'm-call-e2ee text-positive' : '']),
                    "data-e2ee": _ctx.label.state
                  }, {
                    default: _withCtx(() => [
                      _createTextVNode(_toDisplayString(_ctx.label.short), 1),
                      _createVNode(_component_q_tooltip, { "max-width": "320px" }, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.label.banner), 1)
                        ]),
                        _: 1
                      })
                    ]),
                    _: 1
                  }, 8, ["icon", "class", "data-e2ee"])
                ], 512), [
                  [_vShow, !_ctx.call.hostPip]
                ]),
                _createVNode(_component_m_call_presentation, {
                  view: _ctx.view,
                  folded: _ctx.float
                }, null, 8, ["view", "folded"]),
                (_ctx.call.stage.kind !== 'board' && !(_ctx.moquiCall().shareKind(_ctx.call.stage.kind) && _ctx.call.stage.callLegId !== _ctx.call.legId))
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 1,
                      class: "col relative-position m-call-stage",
                      style: _normalizeStyle([{minHeight: _ctx.float ? '96px' : '240px'}, {"background":"#000","border-radius":"12px","overflow":"hidden"}])
                    }, [
                      (_ctx.main)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: _ctx.main.key,
                            class: "m-call-tile absolute-full"
                          }, [
                            _createVNode(_component_m_call_video, {
                              stream: _ctx.main.stream,
                              muted: "",
                              style: _normalizeStyle(_ctx.main.screen ? 'width:100%;height:100%;object-fit:contain' : 'width:100%;height:100%;object-fit:cover')
                            }, null, 8, ["stream", "style"]),
                            _createElementVNode("div", { class: "absolute-bottom-left q-pa-sm text-white text-caption" }, _toDisplayString(_ctx.main.name), 1)
                          ]))
                        : (_openBlock(), _createElementBlock("div", {
                            key: 1,
                            class: "absolute-full column flex-center text-white m-call-voice"
                          }, [
                            (_ctx.personAgentLeg && _ctx.call.agentFaceVersion)
                              ? (_openBlock(), _createBlock(_component_m_call_agent_face, {
                                  key: 0,
                                  "leg-id": _ctx.personAgentLeg,
                                  "user-id": _ctx.person.userId || undefined,
                                  name: _ctx.person.displayName,
                                  version: _ctx.call.agentFaceVersion,
                                  style: {"width":"min(86vw,52vh)","height":"min(86vw,52vh)","border-radius":"16px","overflow":"hidden"}
                                }, null, 8, ["leg-id", "user-id", "name", "version"]))
                              : (_openBlock(), _createBlock(_component_m_avatar, {
                                  key: 1,
                                  name: _ctx.person.displayName,
                                  "user-id": _ctx.person.userId || undefined,
                                  size: "120px"
                                }, null, 8, ["name", "user-id"])),
                            _createElementVNode("div", { class: "text-h6 q-mt-md text-center q-px-md" }, _toDisplayString(_ctx.person.displayName), 1),
                            _createElementVNode("div", {
                              class: "text-caption",
                              style: {"opacity":".8"}
                            }, _toDisplayString(_ctx.view.video ? _ctx.t('Video call') : _ctx.t('Voice call')), 1)
                          ])),
                      (_ctx.strip.length)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 2,
                            class: "absolute-top-left row no-wrap q-gutter-xs q-pa-xs"
                          }, [
                            (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.strip, (r) => {
                              return (_openBlock(), _createElementBlock("div", {
                                key: r.legId,
                                class: "m-call-tile",
                                style: {"width":"72px","height":"96px","border-radius":"8px","overflow":"hidden","background":"#222"}
                              }, [
                                _createVNode(_component_m_call_video, {
                                  stream: r.stream,
                                  muted: "",
                                  style: {"width":"100%","height":"100%","object-fit":"cover"}
                                }, null, 8, ["stream"])
                              ]))
                            }), 128))
                          ]))
                        : _createCommentVNode("", true),
                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.remotes.filter((x) => x.reaction), (r) => {
                        return (_openBlock(), _createElementBlock("div", {
                          key: 'r' + r.legId,
                          class: "absolute-center text-h3"
                        }, _toDisplayString(r.reaction), 1))
                      }), 128)),
                      (_ctx.selfVideo)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 3,
                            class: "absolute-bottom-right q-ma-sm m-call-self",
                            style: {"width":"96px","height":"128px","border-radius":"8px","overflow":"hidden","background":"#222","box-shadow":"0 2px 8px rgba(0,0,0,.5)"}
                          }, [
                            _createVNode(_component_m_call_video, {
                              stream: _ctx.selfVideo,
                              muted: "",
                              mirror: "",
                              style: {"width":"100%","height":"100%","object-fit":"cover"}
                            }, null, 8, ["stream"])
                          ]))
                        : _createCommentVNode("", true)
                    ], 4))
                  : _createCommentVNode("", true),
                (true && (_ctx.call.captions.on || _ctx.call.captions.unavailable || _ctx.call.looks.length))
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 2,
                      class: "m-call-captions q-pa-sm rounded-borders",
                      style: {"background":"rgba(0,0,0,.78)","color":"#fff"},
                      "aria-live": "polite"
                    }, [
                      (_ctx.call.captions.on || _ctx.call.captions.unavailable)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 0,
                            class: "text-caption",
                            style: {"opacity":".85"}
                          }, [
                            _createVNode(_component_q_icon, {
                              name: "sym_o_closed_caption",
                              class: "q-mr-xs"
                            }),
                            _createTextVNode(_toDisplayString(_ctx.captionNotice), 1)
                          ]))
                        : _createCommentVNode("", true),
                      (_ctx.call.captions.on && _ctx.call.captions.assistWatch)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 1,
                            class: "m-call-watch text-caption"
                          }, [
                            _createVNode(_component_q_icon, {
                              name: "sym_o_smart_display",
                              class: "q-mr-xs"
                            }),
                            _createTextVNode(_toDisplayString(_ctx.t('Assist may watch: while it talks with someone it sees the shared screen, or the camera of who speaks')), 1),
                            (_ctx.call.captions.watched)
                              ? (_openBlock(), _createElementBlock("strong", {
                                  key: 0,
                                  class: "m-call-watched"
                                }, _toDisplayString(' ' + (_ctx.call.captions.watched === 'screen' ? _ctx.t('It sees your screen now.') : _ctx.t('It sees your camera now.'))), 1))
                              : _createCommentVNode("", true),
                            (!_ctx.moquiCall().guest)
                              ? (_openBlock(), _createBlock(_component_q_toggle, {
                                  key: 1,
                                  dense: "",
                                  dark: "",
                                  class: "m-call-my-watch q-ml-sm",
                                  "model-value": _ctx.call.captions.myWatch,
                                  label: _ctx.t('My camera and what I share too'),
                                  "onUpdate:modelValue": v => _ctx.moquiCall().allowWatch(v)
                                }, null, 8, ["model-value", "label", "onUpdate:modelValue"]))
                              : _createCommentVNode("", true)
                          ]))
                        : _createCommentVNode("", true),
                      (_ctx.call.captions.assistWith)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 2,
                            class: "m-call-assist-with text-caption"
                          }, [
                            _createVNode(_component_q_icon, {
                              name: "sym_o_graphic_eq",
                              class: "q-mr-xs"
                            }),
                            _createTextVNode(_toDisplayString(_ctx.moquiCall().assistWithText()), 1)
                          ]))
                        : _createCommentVNode("", true),
                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.call.looks, (one) => {
                        return (_openBlock(), _createElementBlock("div", {
                          key: one.id,
                          class: "m-call-look text-caption"
                        }, [
                          _createVNode(_component_q_icon, {
                            name: "sym_o_visibility",
                            class: "q-mr-xs"
                          }),
                          _createTextVNode(_toDisplayString(_ctx.moquiCall().lookText(one)), 1)
                        ]))
                      }), 128)),
                      (_ctx.call.captions.unavailable)
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 3,
                            class: "text-caption text-warning"
                          }, [
                            _createVNode(_component_q_icon, {
                              name: "sym_o_warning",
                              class: "q-mr-xs"
                            }),
                            _createTextVNode(_toDisplayString(_ctx.t('Captions are unavailable')) + ": " + _toDisplayString(_ctx.call.captions.unavailable), 1)
                          ]))
                        : _createCommentVNode("", true),
                      (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.captionLines, (line) => {
                        return (_openBlock(), _createElementBlock("div", {
                          key: line.key,
                          class: "text-body2"
                        }, [
                          _createElementVNode("span", { class: "text-weight-bold" }, _toDisplayString(line.name) + ":", 1),
                          _createTextVNode(),
                          _createElementVNode("span", {
                            style: _normalizeStyle(line.gap ? 'opacity:.6' : '')
                          }, _toDisplayString(line.text), 5)
                        ]))
                      }), 128))
                    ]))
                  : _createCommentVNode("", true),
                _withDirectives(_createElementVNode("div", { class: "row justify-center items-center no-wrap q-gutter-sm q-py-sm m-call-controls" }, [
                  (!_ctx.call.settings.pushToTalk)
                    ? (_openBlock(), _createBlock(_component_q_btn, {
                        key: 0,
                        round: "",
                        unelevated: "",
                        color: _ctx.call.muted ? 'negative' : 'grey-8',
                        icon: _ctx.call.muted ? 'sym_o_mic_off' : 'sym_o_mic',
                        "aria-label": _ctx.call.muted ? _ctx.t('Unmute') : _ctx.t('Mute'),
                        onClick: $event => (_ctx.moquiCall().toggleMute())
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_tooltip, null, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.call.muted ? _ctx.t('Unmute') : _ctx.t('Mute')), 1)
                            ]),
                            _: 1
                          })
                        ]),
                        _: 1
                      }, 8, ["color", "icon", "aria-label", "onClick"]))
                    : (_openBlock(), _createBlock(_component_q_btn, {
                        key: 1,
                        round: "",
                        unelevated: "",
                        color: _ctx.call.talking ? 'positive' : 'grey-8',
                        icon: _ctx.call.talking ? 'sym_o_mic' : 'sym_o_mic_off',
                        class: "m-call-talk",
                        "aria-label": _ctx.t('Hold to talk'),
                        "aria-pressed": _ctx.call.talking ? 'true' : 'false',
                        onPointerdown: _withModifiers($event => (_ctx.moquiCall().talkDown()), ["stop"]),
                        onPointerup: $event => (_ctx.moquiCall().talkUp()),
                        onPointercancel: $event => (_ctx.moquiCall().talkUp()),
                        onPointerleave: $event => (_ctx.moquiCall().talkUp()),
                        onContextmenu: _withModifiers(() => {}, ["prevent"]),
                        onClick: _withModifiers(() => {}, ["stop"])
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_tooltip, null, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.call.talkHint ? _ctx.t('You are speaking: hold Space or this button to talk') : _ctx.t('Hold to talk (Space)')), 1)
                            ]),
                            _: 1
                          }),
                          (_ctx.call.talkHint)
                            ? (_openBlock(), _createBlock(_component_q_badge, {
                                key: 0,
                                floating: "",
                                color: "warning",
                                rounded: "",
                                class: "m-call-talk-hint"
                              }))
                            : _createCommentVNode("", true)
                        ]),
                        _: 1
                      }, 8, ["color", "icon", "aria-label", "aria-pressed", "onPointerdown", "onPointerup", "onPointercancel", "onPointerleave", "onContextmenu", "onClick"])),
                  (_ctx.hostRoutes.length)
                    ? (_openBlock(), _createBlock(_component_q_btn, {
                        key: 2,
                        round: "",
                        unelevated: "",
                        color: _ctx.call.hostAudio.route === 'speaker' ? 'primary' : 'grey-8',
                        icon: _ctx.routeIcon,
                        class: "m-call-route",
                        "aria-label": _ctx.t('Audio')
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_tooltip, null, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.t('Audio')), 1)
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
                                  (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.hostRoutes, (r) => {
                                    return _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                      key: r,
                                      clickable: "",
                                      active: _ctx.call.hostAudio.route === r,
                                      "data-route": r,
                                      onClick: $event => (_ctx.moquiCall().chooseHostRoute(r))
                                    }, {
                                      default: _withCtx(() => [
                                        _createVNode(_component_q_item_section, null, {
                                          default: _withCtx(() => [
                                            _createTextVNode(_toDisplayString(_ctx.routeLabel(r)), 1)
                                          ]),
                                          _: 2
                                        }, 1024)
                                      ]),
                                      _: 2
                                    }, 1032, ["active", "data-route", "onClick"])), [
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
                      }, 8, ["color", "icon", "aria-label"]))
                    : _createCommentVNode("", true),
                  (_ctx.canOutput)
                    ? (_openBlock(), _createBlock(_component_q_btn, {
                        key: 3,
                        round: "",
                        unelevated: "",
                        color: "grey-8",
                        icon: "sym_o_volume_up",
                        "aria-label": _ctx.t('Speaker')
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_tooltip, null, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.t('Speaker')), 1)
                            ]),
                            _: 1
                          }),
                          _createVNode(_component_q_menu, null, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_list, {
                                dense: "",
                                style: {"min-width":"220px"}
                              }, {
                                default: _withCtx(() => [
                                  (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.call.outputs, (d, i) => {
                                    return _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                      key: d.deviceId,
                                      clickable: "",
                                      active: (_ctx.call.settings.audioOut || 'default') === d.deviceId,
                                      onClick: $event => (_ctx.moquiCall().chooseOutput(d.deviceId))
                                    }, {
                                      default: _withCtx(() => [
                                        _createVNode(_component_q_item_section, null, {
                                          default: _withCtx(() => [
                                            _createTextVNode(_toDisplayString(_ctx.outputLabel(d, i)), 1)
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
                            ]),
                            _: 1
                          })
                        ]),
                        _: 1
                      }, 8, ["aria-label"]))
                    : _createCommentVNode("", true),
                  _createVNode(_component_q_btn, {
                    round: "",
                    unelevated: "",
                    color: _ctx.hasVideo ? 'grey-8' : 'negative',
                    icon: _ctx.hasVideo ? 'sym_o_videocam' : 'sym_o_videocam_off',
                    class: "m-call-video-toggle",
                    "aria-label": _ctx.hasVideo ? _ctx.t('Turn off video') : _ctx.t('Turn on video'),
                    onClick: $event => (_ctx.moquiCall().toggleVideo())
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_tooltip, null, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.hasVideo ? _ctx.t('Turn off video') : _ctx.t('Turn on video')), 1)
                        ]),
                        _: 1
                      })
                    ]),
                    _: 1
                  }, 8, ["color", "icon", "aria-label", "onClick"]),
                  (_ctx.canFlip)
                    ? (_openBlock(), _createBlock(_component_q_btn, {
                        key: 4,
                        round: "",
                        unelevated: "",
                        color: "grey-8",
                        icon: "sym_o_cameraswitch",
                        "aria-label": _ctx.t('Switch camera'),
                        onClick: $event => (_ctx.moquiCall().flipCamera())
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_tooltip, null, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.t('Switch camera')), 1)
                            ]),
                            _: 1
                          })
                        ]),
                        _: 1
                      }, 8, ["aria-label", "onClick"]))
                    : _createCommentVNode("", true),
                  (_ctx.view.status !== 'ended' && _ctx.has('addParticipant'))
                    ? (_openBlock(), _createBlock(_component_q_btn, {
                        key: 5,
                        round: "",
                        unelevated: "",
                        color: "grey-8",
                        icon: "sym_o_person_add",
                        "aria-label": _ctx.t('Add people'),
                        onClick: _ctx.addPeople
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_tooltip, null, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.t('Add people')), 1)
                            ]),
                            _: 1
                          })
                        ]),
                        _: 1
                      }, 8, ["aria-label", "onClick"]))
                    : _createCommentVNode("", true),
                  (_ctx.hasPhone)
                    ? (_openBlock(), _createBlock(_component_q_btn, {
                        key: 6,
                        round: "",
                        unelevated: "",
                        color: "grey-8",
                        icon: "sym_o_dialpad",
                        "aria-label": _ctx.t('Keypad')
                      }, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_tooltip, null, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.t('Keypad')), 1)
                            ]),
                            _: 1
                          }),
                          _createVNode(_component_q_menu, null, {
                            default: _withCtx(() => [
                              _createElementVNode("div", {
                                class: "q-pa-sm",
                                style: {"display":"grid","grid-template-columns":"repeat(3,48px)","gap":"4px"}
                              }, [
                                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.keys, (key) => {
                                  return (_openBlock(), _createBlock(_component_q_btn, {
                                    key: key,
                                    outline: "",
                                    dense: "",
                                    size: "lg",
                                    onClick: $event => (_ctx.dtmf(key))
                                  }, {
                                    default: _withCtx(() => [
                                      _createTextVNode(_toDisplayString(key), 1)
                                    ]),
                                    _: 2
                                  }, 1032, ["onClick"]))
                                }), 128))
                              ])
                            ]),
                            _: 1
                          })
                        ]),
                        _: 1
                      }, 8, ["aria-label"]))
                    : _createCommentVNode("", true),
                  _createVNode(_component_q_btn, {
                    round: "",
                    unelevated: "",
                    color: "grey-8",
                    icon: "sym_o_more_vert",
                    "aria-label": _ctx.t('More')
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_menu, null, {
                        default: _withCtx(() => [
                          _createVNode(_component_q_list, {
                            dense: "",
                            style: {"min-width":"220px"}
                          }, {
                            default: _withCtx(() => [
                              _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                clickable: "",
                                onClick: $event => (_ctx.moquiCall().toggleHand())
                              }, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_item_section, { avatar: "" }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_icon, {
                                        name: "sym_o_back_hand",
                                        color: _ctx.call.hand ? 'warning' : undefined
                                      }, null, 8, ["color"])
                                    ]),
                                    _: 1
                                  }),
                                  _createVNode(_component_q_item_section, null, {
                                    default: _withCtx(() => [
                                      _createTextVNode(_toDisplayString(_ctx.call.hand ? _ctx.t('Lower your hand') : _ctx.t('Raise your hand')), 1)
                                    ]),
                                    _: 1
                                  })
                                ]),
                                _: 1
                              }, 8, ["onClick"])), [
                                [_directive_close_popup]
                              ]),
                              (_ctx.has('startCaptions') && (_ctx.call.captions.allowed || _ctx.call.captions.on))
                                ? _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                    key: 0,
                                    clickable: "",
                                    onClick: $event => (_ctx.moquiCall().toggleCaptions())
                                  }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_item_section, { avatar: "" }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_icon, { name: "sym_o_closed_caption" })
                                        ]),
                                        _: 1
                                      }),
                                      _createVNode(_component_q_item_section, null, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(_ctx.call.captions.on ? _ctx.t('Turn off captions') : _ctx.t('Turn on captions')), 1)
                                        ]),
                                        _: 1
                                      })
                                    ]),
                                    _: 1
                                  }, 8, ["onClick"])), [
                                    [_directive_close_popup]
                                  ])
                                : _createCommentVNode("", true),
                              (_ctx.isHost && _ctx.has('startCallAssist') && (_ctx.call.captions.assistAllowed || _ctx.call.captions.assist))
                                ? _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                    key: 1,
                                    clickable: "",
                                    class: "m-call-assist",
                                    onClick: $event => (_ctx.moquiCall().toggleAssist())
                                  }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_item_section, { avatar: "" }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_icon, {
                                            name: "sym_o_assistant",
                                            color: _ctx.call.captions.assist ? 'primary' : undefined
                                          }, null, 8, ["color"])
                                        ]),
                                        _: 1
                                      }),
                                      _createVNode(_component_q_item_section, null, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(_ctx.call.captions.assist ? _ctx.t('Stop Assist listening') : _ctx.t('Let Assist listen')), 1)
                                        ]),
                                        _: 1
                                      })
                                    ]),
                                    _: 1
                                  }, 8, ["onClick"])), [
                                    [_directive_close_popup]
                                  ])
                                : _createCommentVNode("", true),
                              (_ctx.isHost && _ctx.has('startCallAssist') && _ctx.call.captions.assistLiveAllowed && !_ctx.call.captions.assist)
                                ? _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                    key: 2,
                                    clickable: "",
                                    class: "m-call-assist-live",
                                    onClick: $event => (_ctx.moquiCall().toggleAssist(true))
                                  }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_item_section, { avatar: "" }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_icon, { name: "sym_o_graphic_eq" })
                                        ]),
                                        _: 1
                                      }),
                                      _createVNode(_component_q_item_section, null, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(_ctx.t('Let Assist talk with who calls it')), 1)
                                        ]),
                                        _: 1
                                      })
                                    ]),
                                    _: 1
                                  }, 8, ["onClick"])), [
                                    [_directive_close_popup]
                                  ])
                                : _createCommentVNode("", true),
                              (_ctx.isHost && _ctx.has('setAssistLook') && _ctx.call.captions.assist)
                                ? _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                    key: 3,
                                    clickable: "",
                                    class: "m-call-assist-look",
                                    onClick: $event => (_ctx.moquiCall().toggleAssistLook())
                                  }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_item_section, { avatar: "" }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_icon, {
                                            name: _ctx.call.captions.assistLook ? 'sym_o_visibility' : 'sym_o_visibility_off',
                                            color: _ctx.call.captions.assistLook ? 'primary' : undefined
                                          }, null, 8, ["name", "color"])
                                        ]),
                                        _: 1
                                      }),
                                      _createVNode(_component_q_item_section, null, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(_ctx.call.captions.assistLook ? _ctx.t('Stop Assist looking at shared screens') : _ctx.t('Let Assist look at shared screens')), 1)
                                        ]),
                                        _: 1
                                      })
                                    ]),
                                    _: 1
                                  }, 8, ["onClick"])), [
                                    [_directive_close_popup]
                                  ])
                                : _createCommentVNode("", true),
                              (_ctx.isHost && _ctx.has('setAssistWatch') && _ctx.call.captions.assist && _ctx.call.captions.assistLive && (_ctx.call.captions.assistWatchAllowed || _ctx.call.captions.assistWatch))
                                ? _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                    key: 4,
                                    clickable: "",
                                    class: "m-call-assist-watch",
                                    onClick: $event => (_ctx.moquiCall().toggleAssistWatch())
                                  }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_item_section, { avatar: "" }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_icon, {
                                            name: "sym_o_smart_display",
                                            color: _ctx.call.captions.assistWatch ? 'primary' : undefined
                                          }, null, 8, ["color"])
                                        ]),
                                        _: 1
                                      }),
                                      _createVNode(_component_q_item_section, null, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(_ctx.call.captions.assistWatch ? _ctx.t('Stop Assist watching') : _ctx.t('Let Assist watch')), 1)
                                        ]),
                                        _: 1
                                      })
                                    ]),
                                    _: 1
                                  }, 8, ["onClick"])), [
                                    [_directive_close_popup]
                                  ])
                                : _createCommentVNode("", true),
                              (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.ownTabs, (tab) => {
                                return _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                  key: tab.legId,
                                  clickable: "",
                                  class: "m-call-hear-tab",
                                  onClick: $event => (_ctx.hearTab(tab))
                                }, {
                                  default: _withCtx(() => [
                                    _createVNode(_component_q_item_section, { avatar: "" }, {
                                      default: _withCtx(() => [
                                        _createVNode(_component_q_icon, {
                                          name: tab.heard ? 'sym_o_volume_up' : 'sym_o_volume_off'
                                        }, null, 8, ["name"])
                                      ]),
                                      _: 2
                                    }, 1024),
                                    _createVNode(_component_q_item_section, null, {
                                      default: _withCtx(() => [
                                        _createVNode(_component_q_item_label, null, {
                                          default: _withCtx(() => [
                                            _createTextVNode(_toDisplayString(tab.heard ? _ctx.t('Stop hearing this tab') : _ctx.t('Hear this tab')), 1)
                                          ]),
                                          _: 2
                                        }, 1024),
                                        _createVNode(_component_q_item_label, { caption: "" }, {
                                          default: _withCtx(() => [
                                            _createTextVNode(_toDisplayString(tab.name), 1)
                                          ]),
                                          _: 2
                                        }, 1024)
                                      ]),
                                      _: 2
                                    }, 1024)
                                  ]),
                                  _: 2
                                }, 1032, ["onClick"])), [
                                  [_directive_close_popup]
                                ])
                              }), 128)),
                              (_ctx.extActions)
                                ? (_openBlock(), _createBlock(_component_m_ext_actions, {
                                    key: 5,
                                    slot: "call-actions",
                                    path: _ctx.extPath,
                                    item: _ctx.extItem
                                  }, null, 8, ["path", "item"]))
                                : _createCommentVNode("", true),
                              (!_ctx.panel)
                                ? _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                    key: 6,
                                    clickable: "",
                                    onClick: $event => (_ctx.moquiCall().minimize())
                                  }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_item_section, { avatar: "" }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_icon, { name: "sym_o_close_fullscreen" })
                                        ]),
                                        _: 1
                                      }),
                                      _createVNode(_component_q_item_section, null, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(_ctx.t('Back to the app')), 1)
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
                  _createVNode(_component_q_btn, {
                    round: "",
                    unelevated: "",
                    color: "negative",
                    icon: "sym_o_call_end",
                    size: "lg",
                    "aria-label": _ctx.t('Leave'),
                    onClick: $event => (_ctx.moquiCall().leave())
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_tooltip, null, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.t('Leave')), 1)
                        ]),
                        _: 1
                      })
                    ]),
                    _: 1
                  }, 8, ["aria-label", "onClick"])
                ], 512), [
                  [_vShow, !_ctx.call.hostPip]
                ])
              ], 6))
            }
        } },
        "m-call-context": { hash: "b23dfddb", make: function (Vue) {
            const { renderList: _renderList, Fragment: _Fragment, openBlock: _openBlock, createElementBlock: _createElementBlock, resolveComponent: _resolveComponent, createVNode: _createVNode, toDisplayString: _toDisplayString, createCommentVNode: _createCommentVNode } = Vue

            return function render(_ctx, _cache) {
              const _component_q_icon = _resolveComponent("q-icon")

              return (_ctx.contacts.length || _ctx.records.length)
                ? (_openBlock(), _createElementBlock("div", {
                    key: 0,
                    class: "m-call-context"
                  }, [
                    (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.contacts, (c) => {
                      return (_openBlock(), _createElementBlock("div", {
                        key: c.sourceId + c.url + c.name,
                        class: "text-caption"
                      }, [
                        _createVNode(_component_q_icon, {
                          name: c.kind === 'organization' ? 'sym_o_domain' : 'sym_o_person',
                          size: "16px",
                          class: "q-mr-xs"
                        }, null, 8, ["name"]),
                        (c.url)
                          ? (_openBlock(), _createElementBlock("a", {
                              key: 0,
                              href: c.url
                            }, _toDisplayString(c.name), 9, ["href"]))
                          : (_openBlock(), _createElementBlock("span", { key: 1 }, _toDisplayString(c.name), 1)),
                        (c.detail)
                          ? (_openBlock(), _createElementBlock("span", {
                              key: 2,
                              class: "m-muted"
                            }, " · " + _toDisplayString(c.detail), 1))
                          : _createCommentVNode("", true)
                      ]))
                    }), 128)),
                    (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.records, (r) => {
                      return (_openBlock(), _createElementBlock("div", {
                        key: r.sourceId + r.url + r.title,
                        class: "text-caption"
                      }, [
                        _createVNode(_component_q_icon, {
                          name: "sym_o_assignment",
                          size: "16px",
                          class: "q-mr-xs"
                        }),
                        (r.url)
                          ? (_openBlock(), _createElementBlock("a", {
                              key: 0,
                              href: r.url
                            }, _toDisplayString(r.title), 9, ["href"]))
                          : (_openBlock(), _createElementBlock("span", { key: 1 }, _toDisplayString(r.title), 1)),
                        (r.status)
                          ? (_openBlock(), _createElementBlock("span", {
                              key: 2,
                              class: "m-muted"
                            }, " · " + _toDisplayString(r.status), 1))
                          : _createCommentVNode("", true)
                      ]))
                    }), 128))
                  ]))
                : _createCommentVNode("", true)
            }
        } },
        "m-call-dock": { hash: "b311dc54", make: function (Vue) {
            const { resolveComponent: _resolveComponent, createVNode: _createVNode, Teleport: _Teleport, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, renderList: _renderList, Fragment: _Fragment, createElementBlock: _createElementBlock, toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, createTextVNode: _createTextVNode, withCtx: _withCtx, resolveDirective: _resolveDirective, withDirectives: _withDirectives, withKeys: _withKeys, normalizeClass: _normalizeClass, withModifiers: _withModifiers, normalizeStyle: _normalizeStyle } = Vue

            return function render(_ctx, _cache) {
              const _component_m_call = _resolveComponent("m-call")
              const _component_m_call_audio = _resolveComponent("m-call-audio")
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_m_call_context = _resolveComponent("m-call-context")
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_separator = _resolveComponent("q-separator")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_menu = _resolveComponent("q-menu")
              const _component_q_card_section = _resolveComponent("q-card-section")
              const _component_q_card_actions = _resolveComponent("q-card-actions")
              const _component_q_card = _resolveComponent("q-card")
              const _component_q_page_sticky = _resolveComponent("q-page-sticky")
              const _component_q_input = _resolveComponent("q-input")
              const _component_q_dialog = _resolveComponent("q-dialog")
              const _component_q_banner = _resolveComponent("q-banner")
              const _component_m_call_video = _resolveComponent("m-call-video")
              const _component_m_call_presentation = _resolveComponent("m-call-presentation")
              const _component_q_space = _resolveComponent("q-space")
              const _component_q_badge = _resolveComponent("q-badge")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_openBlock(), _createElementBlock("div", { class: "m-call-dock" }, [
                (_ctx.floatTarget)
                  ? (_openBlock(), _createBlock(_Teleport, {
                      key: 0,
                      to: _ctx.floatTarget
                    }, [
                      _createVNode(_component_m_call, {
                        "call-session-id": _ctx.call.current,
                        float: ""
                      }, null, 8, ["call-session-id"])
                    ], 8, ["to"]))
                  : _createCommentVNode("", true),
                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.remotes, (r) => {
                  return (_openBlock(), _createBlock(_component_m_call_audio, {
                    key: 'a' + r.legId,
                    stream: r.stream,
                    "sink-id": _ctx.call.settings.audioOut
                  }, null, 8, ["stream", "sink-id"]))
                }), 128)),
                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.remotes, (r) => {
                  return (_openBlock(), _createBlock(_component_m_call_audio, {
                    key: 's' + r.legId,
                    stream: r.screen,
                    "sink-id": _ctx.call.settings.audioOut
                  }, null, 8, ["stream", "sink-id"]))
                }), 128)),
                (_ctx.ringingCalls.length)
                  ? (_openBlock(), _createBlock(_component_q_page_sticky, {
                      key: 1,
                      position: "top",
                      offset: [0, 8],
                      style: {"z-index":"2600"}
                    }, {
                      default: _withCtx(() => [
                        (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.ringingCalls, (view) => {
                          return (_openBlock(), _createBlock(_component_q_card, {
                            key: view.callSessionId,
                            class: "m-call-ring q-mb-sm",
                            style: {"min-width":"300px","max-width":"96vw"}
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_card_section, { class: "row items-center no-wrap q-py-sm" }, {
                                default: _withCtx(() => [
                                  _createVNode(_component_q_icon, {
                                    name: view.video ? 'sym_o_videocam' : 'sym_o_call',
                                    size: "28px",
                                    class: "q-mr-sm"
                                  }, null, 8, ["name"]),
                                  _createElementVNode("div", { class: "col" }, [
                                    _createElementVNode("div", { class: "text-subtitle2" }, _toDisplayString(_ctx.fromName(view)), 1),
                                    (view.roomName)
                                      ? (_openBlock(), _createElementBlock("div", {
                                          key: 0,
                                          class: "text-caption m-call-ring-room"
                                        }, _toDisplayString(view.roomName), 1))
                                      : _createCommentVNode("", true),
                                    _createElementVNode("div", { class: "text-caption m-muted" }, [
                                      _createTextVNode(_toDisplayString(view.video ? _ctx.t('Video call') : _ctx.t('Audio call')), 1),
                                      (view.e2ee)
                                        ? (_openBlock(), _createElementBlock("span", { key: 0 }, [
                                            _createTextVNode(" · "),
                                            _createVNode(_component_q_icon, {
                                              name: "sym_o_lock",
                                              size: "14px"
                                            }),
                                            _createTextVNode(" " + _toDisplayString(_ctx.t('End-to-end encrypted')), 1)
                                          ]))
                                        : _createCommentVNode("", true)
                                    ]),
                                    (_ctx.waiting(view))
                                      ? (_openBlock(), _createElementBlock("div", {
                                          key: 1,
                                          class: "text-caption text-warning m-call-waiting"
                                        }, _toDisplayString(_ctx.t('You are in another call')), 1))
                                      : _createCommentVNode("", true),
                                    _createVNode(_component_m_call_context, {
                                      "call-session-id": view.callSessionId,
                                      dense: ""
                                    }, null, 8, ["call-session-id"])
                                  ]),
                                  (!_ctx.waiting(view))
                                    ? (_openBlock(), _createElementBlock(_Fragment, { key: 0 }, [
                                        _createVNode(_component_q_btn, {
                                          round: "",
                                          unelevated: "",
                                          color: "positive",
                                          icon: "sym_o_call",
                                          class: "q-ml-sm",
                                          "aria-label": _ctx.answerLabel(view),
                                          onClick: $event => (_ctx.answer(view, view.video))
                                        }, {
                                          default: _withCtx(() => [
                                            _createVNode(_component_q_tooltip, null, {
                                              default: _withCtx(() => [
                                                _createTextVNode(_toDisplayString(_ctx.answerLabel(view)), 1)
                                              ]),
                                              _: 2
                                            }, 1024)
                                          ]),
                                          _: 2
                                        }, 1032, ["aria-label", "onClick"]),
                                        (view.video)
                                          ? (_openBlock(), _createBlock(_component_q_btn, {
                                              key: 0,
                                              round: "",
                                              flat: "",
                                              color: "positive",
                                              icon: "sym_o_mic",
                                              class: "q-ml-xs",
                                              "aria-label": _ctx.answerLabel(view, true),
                                              onClick: $event => (_ctx.answer(view, false))
                                            }, {
                                              default: _withCtx(() => [
                                                _createVNode(_component_q_tooltip, null, {
                                                  default: _withCtx(() => [
                                                    _createTextVNode(_toDisplayString(_ctx.answerLabel(view, true)), 1)
                                                  ]),
                                                  _: 2
                                                }, 1024)
                                              ]),
                                              _: 2
                                            }, 1032, ["aria-label", "onClick"]))
                                          : _createCommentVNode("", true)
                                      ], 64))
                                    : _createCommentVNode("", true),
                                  (view.kind !== 'phone')
                                    ? (_openBlock(), _createBlock(_component_q_btn, {
                                        key: 1,
                                        round: "",
                                        flat: "",
                                        icon: "sym_o_sms",
                                        class: "q-ml-xs m-call-quick",
                                        "aria-label": _ctx.t('Decline with a message')
                                      }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_tooltip, null, {
                                            default: _withCtx(() => [
                                              _createTextVNode(_toDisplayString(_ctx.t('Decline with a message')), 1)
                                            ]),
                                            _: 1
                                          }),
                                          _createVNode(_component_q_menu, null, {
                                            default: _withCtx(() => [
                                              _createVNode(_component_q_list, {
                                                dense: "",
                                                style: {"min-width":"240px"}
                                              }, {
                                                default: _withCtx(() => [
                                                  (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.quickTexts, (text) => {
                                                    return _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                                      key: text,
                                                      clickable: "",
                                                      onClick: $event => (_ctx.declineWith(view, text))
                                                    }, {
                                                      default: _withCtx(() => [
                                                        _createVNode(_component_q_item_section, null, {
                                                          default: _withCtx(() => [
                                                            _createTextVNode(_toDisplayString(text), 1)
                                                          ]),
                                                          _: 2
                                                        }, 1024)
                                                      ]),
                                                      _: 2
                                                    }, 1032, ["onClick"])), [
                                                      [_directive_close_popup]
                                                    ])
                                                  }), 128)),
                                                  _createVNode(_component_q_separator),
                                                  _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                                    clickable: "",
                                                    onClick: $event => (_ctx.writeMessage(view))
                                                  }, {
                                                    default: _withCtx(() => [
                                                      _createVNode(_component_q_item_section, { avatar: "" }, {
                                                        default: _withCtx(() => [
                                                          _createVNode(_component_q_icon, { name: "sym_o_edit" })
                                                        ]),
                                                        _: 1
                                                      }),
                                                      _createVNode(_component_q_item_section, null, {
                                                        default: _withCtx(() => [
                                                          _createTextVNode(_toDisplayString(_ctx.t('Write a message')), 1)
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
                                    : _createCommentVNode("", true),
                                  _createVNode(_component_q_btn, {
                                    round: "",
                                    unelevated: "",
                                    color: "negative",
                                    icon: "sym_o_call_end",
                                    class: "q-ml-xs",
                                    "aria-label": _ctx.t('Decline'),
                                    onClick: $event => (_ctx.decline(view))
                                  }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_tooltip, null, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(_ctx.t('Decline')), 1)
                                        ]),
                                        _: 1
                                      })
                                    ]),
                                    _: 1
                                  }, 8, ["aria-label", "onClick"])
                                ]),
                                _: 2
                              }, 1024),
                              (_ctx.waiting(view))
                                ? (_openBlock(), _createBlock(_component_q_card_actions, {
                                    key: 0,
                                    align: "right",
                                    class: "q-pt-none"
                                  }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_btn, {
                                        flat: "",
                                        "no-caps": "",
                                        color: "negative",
                                        icon: "sym_o_call_end",
                                        label: _ctx.t('End and answer'),
                                        onClick: $event => (_ctx.endAndAnswer(view))
                                      }, null, 8, ["label", "onClick"]),
                                      _createVNode(_component_q_btn, {
                                        unelevated: "",
                                        "no-caps": "",
                                        color: "positive",
                                        icon: "sym_o_phone_paused",
                                        label: _ctx.t('Hold and answer'),
                                        onClick: $event => (_ctx.holdAndAnswer(view))
                                      }, null, 8, ["label", "onClick"])
                                    ]),
                                    _: 2
                                  }, 1024))
                                : _createCommentVNode("", true)
                            ]),
                            _: 2
                          }, 1024))
                        }), 128))
                      ]),
                      _: 1
                    }))
                  : _createCommentVNode("", true),
                _createVNode(_component_q_dialog, {
                  "model-value": _ctx.quick.open,
                  "onUpdate:modelValue": v => { if (!v) _ctx.quick.open = false }
                }, {
                  default: _withCtx(() => [
                    _createVNode(_component_q_card, { style: {"min-width":"320px"} }, {
                      default: _withCtx(() => [
                        _createVNode(_component_q_card_section, { class: "text-h6" }, {
                          default: _withCtx(() => [
                            _createTextVNode(_toDisplayString(_ctx.t('Decline with a message')), 1)
                          ]),
                          _: 1
                        }),
                        _createVNode(_component_q_card_section, { class: "q-pt-none" }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_input, {
                              modelValue: _ctx.quick.text,
                              "onUpdate:modelValue": $event => ((_ctx.quick.text) = $event),
                              autofocus: "",
                              outlined: "",
                              dense: "",
                              autogrow: "",
                              maxlength: "500",
                              label: _ctx.t('Message'),
                              onKeyup: _withKeys(_ctx.sendQuick, ["enter"])
                            }, null, 8, ["modelValue", "onUpdate:modelValue", "label", "onKeyup"])
                          ]),
                          _: 1
                        }),
                        _createVNode(_component_q_card_actions, { align: "right" }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_btn, {
                              flat: "",
                              "no-caps": "",
                              label: _ctx.t('Cancel'),
                              onClick: $event => (_ctx.quick.open = false)
                            }, null, 8, ["label", "onClick"]),
                            _createVNode(_component_q_btn, {
                              unelevated: "",
                              "no-caps": "",
                              color: "primary",
                              disable: !_ctx.quick.text.trim(),
                              label: _ctx.t('Decline and send'),
                              onClick: _ctx.sendQuick
                            }, null, 8, ["disable", "label", "onClick"])
                          ]),
                          _: 1
                        })
                      ]),
                      _: 1
                    })
                  ]),
                  _: 1
                }, 8, ["model-value", "onUpdate:modelValue"]),
                (_ctx.call.held && !_ctx.ringingCalls.length)
                  ? (_openBlock(), _createBlock(_component_q_page_sticky, {
                      key: 2,
                      position: "top",
                      offset: [0, 8],
                      style: {"z-index":"2070"}
                    }, {
                      default: _withCtx(() => [
                        _createVNode(_component_q_banner, {
                          dense: "",
                          rounded: "",
                          class: "m-tonal m-call-held"
                        }, {
                          avatar: _withCtx(() => [
                            _createVNode(_component_q_icon, {
                              name: "sym_o_phone_paused",
                              color: "warning"
                            })
                          ]),
                          action: _withCtx(() => [
                            _createVNode(_component_q_btn, {
                              flat: "",
                              "no-caps": "",
                              color: "primary",
                              label: _ctx.call.current ? _ctx.t('Swap') : _ctx.t('Resume'),
                              onClick: $event => (_ctx.moquiCall().resume())
                            }, null, 8, ["label", "onClick"]),
                            _createVNode(_component_q_btn, {
                              flat: "",
                              "no-caps": "",
                              color: "negative",
                              label: _ctx.t('Leave'),
                              onClick: $event => (_ctx.moquiCall().leaveHeld())
                            }, null, 8, ["label", "onClick"])
                          ]),
                          default: _withCtx(() => [
                            _createTextVNode(_toDisplayString(_ctx.t('On hold')) + ": " + _toDisplayString(_ctx.call.held.name || _ctx.t('Call')), 1)
                          ]),
                          _: 1
                        })
                      ]),
                      _: 1
                    }))
                  : _createCommentVNode("", true),
                (_ctx.elsewhereWhole.length && !_ctx.ringingCalls.length && !_ctx.onCallScreen)
                  ? (_openBlock(), _createBlock(_component_q_page_sticky, {
                      key: 3,
                      position: "top",
                      offset: [0, _ctx.call.held ? 64 : 8],
                      style: {"z-index":"2050"}
                    }, {
                      default: _withCtx(() => [
                        _createElementVNode("div", { ref: "elsewhere" }, [
                          (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.elsewhereWhole, (view) => {
                            return (_openBlock(), _createBlock(_component_q_banner, {
                              key: 'e' + view.callSessionId,
                              dense: "",
                              rounded: "",
                              class: "m-tonal q-mb-sm m-call-elsewhere"
                            }, {
                              avatar: _withCtx(() => [
                                _createVNode(_component_q_icon, { name: "sym_o_call" })
                              ]),
                              action: _withCtx(() => [
                                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.elsewhereLegs(view), (leg, i) => {
                                  return (_openBlock(), _createBlock(_component_q_btn, {
                                    key: leg.callLegId,
                                    flat: "",
                                    "no-caps": "",
                                    color: "primary",
                                    icon: "sym_o_devices",
                                    label: _ctx.moveLabel(_ctx.elsewhereLegs(view), i),
                                    onClick: $event => (_ctx.moveHere(view, leg))
                                  }, null, 8, ["label", "onClick"]))
                                }), 128)),
                                (_ctx.elsewhereLive(view))
                                  ? (_openBlock(), _createBlock(_component_q_btn, {
                                      key: 0,
                                      flat: "",
                                      "no-caps": "",
                                      color: "primary",
                                      icon: "sym_o_add_call",
                                      class: "m-call-here-too",
                                      label: _ctx.t('Join here too'),
                                      onClick: $event => (_ctx.joinHereToo(view))
                                    }, null, 8, ["label", "onClick"]))
                                  : (_openBlock(), _createBlock(_component_q_btn, {
                                      key: 1,
                                      flat: "",
                                      "no-caps": "",
                                      label: _ctx.t('Return to the call'),
                                      onClick: $event => (_ctx.returnTo(view))
                                    }, null, 8, ["label", "onClick"])),
                                (_ctx.canLeaveElsewhere())
                                  ? (_openBlock(), _createBlock(_component_q_btn, {
                                      key: 2,
                                      flat: "",
                                      "no-caps": "",
                                      color: "negative",
                                      label: _ctx.t('Leave'),
                                      onClick: $event => (_ctx.leaveElsewhere(view))
                                    }, null, 8, ["label", "onClick"]))
                                  : _createCommentVNode("", true),
                                _createVNode(_component_q_btn, {
                                  flat: "",
                                  round: "",
                                  dense: "",
                                  icon: "sym_o_close",
                                  class: "m-call-put-away",
                                  "aria-label": _ctx.t('Do not show this here again'),
                                  onClick: $event => (_ctx.putAway[view.callSessionId] = true)
                                }, {
                                  default: _withCtx(() => [
                                    _createVNode(_component_q_tooltip, null, {
                                      default: _withCtx(() => [
                                        _createTextVNode(_toDisplayString(_ctx.t('Do not show this here again')), 1)
                                      ]),
                                      _: 1
                                    })
                                  ]),
                                  _: 1
                                }, 8, ["aria-label", "onClick"])
                              ]),
                              default: _withCtx(() => [
                                _createTextVNode(_toDisplayString(_ctx.call.movedAway && _ctx.call.movedAway.callSessionId === view.callSessionId ? _ctx.t('The call moved to your other device') : _ctx.t('You are in a call')) + ": " + _toDisplayString(_ctx.titleOf(view)), 1),
                                (_ctx.elsewhereLive(view))
                                  ? (_openBlock(), _createElementBlock("div", {
                                      key: 0,
                                      class: "text-caption m-muted"
                                    }, _toDisplayString(_ctx.hereTooText), 1))
                                  : _createCommentVNode("", true)
                              ]),
                              _: 2
                            }, 1024))
                          }), 128))
                        ], 512)
                      ]),
                      _: 1
                    }, 8, ["offset"]))
                  : _createCommentVNode("", true),
                (_ctx.elsewhereFolded.length && !_ctx.ringingCalls.length && !_ctx.onCallScreen)
                  ? (_openBlock(), _createBlock(_component_q_page_sticky, {
                      key: 4,
                      position: "bottom-right",
                      offset: [16, _ctx.foot + (_ctx.small ? 72 : 16)],
                      style: {"z-index":"2000"}
                    }, {
                      default: _withCtx(() => [
                        (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.elsewhereFolded, (view) => {
                          return (_openBlock(), _createBlock(_component_q_btn, {
                            key: 'f' + view.callSessionId,
                            rounded: "",
                            "no-caps": "",
                            icon: "sym_o_call",
                            class: "m-tonal m-call-elsewhere-folded",
                            label: _ctx.titleOf(view),
                            "aria-label": _ctx.t('You are in a call') + ': ' + _ctx.titleOf(view),
                            onClick: $event => (_ctx.unfold(view))
                          }, null, 8, ["label", "aria-label", "onClick"]))
                        }), 128))
                      ]),
                      _: 1
                    }, 8, ["offset"]))
                  : _createCommentVNode("", true),
                (_ctx.call.lobbyNotice && !_ctx.onCallScreen && !_ctx.ringingCalls.length)
                  ? (_openBlock(), _createBlock(_component_q_page_sticky, {
                      key: 5,
                      position: "top",
                      offset: [0, 8],
                      style: {"z-index":"2060"}
                    }, {
                      default: _withCtx(() => [
                        _createVNode(_component_q_banner, {
                          dense: "",
                          rounded: "",
                          class: "m-tonal"
                        }, {
                          avatar: _withCtx(() => [
                            _createVNode(_component_q_icon, { name: "sym_o_person_add" })
                          ]),
                          action: _withCtx(() => [
                            _createVNode(_component_q_btn, {
                              flat: "",
                              "no-caps": "",
                              label: _ctx.t('Open the call'),
                              onClick: _ctx.openLobby
                            }, null, 8, ["label", "onClick"]),
                            _createVNode(_component_q_btn, {
                              flat: "",
                              round: "",
                              dense: "",
                              icon: "sym_o_close",
                              "aria-label": _ctx.t('Close'),
                              onClick: $event => (_ctx.call.lobbyNotice = null)
                            }, null, 8, ["aria-label", "onClick"])
                          ]),
                          default: _withCtx(() => [
                            _createTextVNode(_toDisplayString(_ctx.call.lobbyNotice.guestName) + " " + _toDisplayString(_ctx.t('is waiting to join your call')), 1)
                          ]),
                          _: 1
                        })
                      ]),
                      _: 1
                    }))
                  : _createCommentVNode("", true),
                (_ctx.panelShown)
                  ? (_openBlock(), _createBlock(_component_q_page_sticky, {
                      key: 6,
                      position: "right",
                      expand: "",
                      style: {"z-index":"2000"}
                    }, {
                      default: _withCtx(() => [
                        _createElementVNode("div", {
                          class: _normalizeClass(["m-call-panel q-pa-sm", _ctx.$q.dark.isActive ? 'bg-dark' : 'bg-white']),
                          style: {"width":"380px","height":"100%","overflow":"auto","border-left":"1px solid rgba(128,128,128,.3)"}
                        }, [
                          _createVNode(_component_m_call, {
                            "call-session-id": _ctx.call.panel,
                            panel: ""
                          }, null, 8, ["call-session-id"])
                        ], 2)
                      ]),
                      _: 1
                    }))
                  : _createCommentVNode("", true),
                (_ctx.small)
                  ? (_openBlock(), _createBlock(_component_q_page_sticky, {
                      key: 7,
                      position: "bottom-right",
                      offset: [16, _ctx.foot + 16],
                      style: {"z-index":"2000"}
                    }, {
                      default: _withCtx(() => [
                        _createVNode(_component_q_card, {
                          class: _normalizeClass(["m-live-call", {'is-folded': _ctx.folded}]),
                          "data-call-keys": "",
                          style: _normalizeStyle(_ctx.folded ? '' : 'width:320px')
                        }, {
                          default: _withCtx(() => [
                            (!_ctx.folded)
                              ? (_openBlock(), _createElementBlock(_Fragment, { key: 0 }, [
                                  _createElementVNode("div", {
                                    class: "m-live-call-media cursor-pointer",
                                    style: {"height":"180px","background":"#000"},
                                    onClick: _ctx.back
                                  }, [
                                    (_ctx.speaker)
                                      ? (_openBlock(), _createBlock(_component_m_call_video, {
                                          key: 0,
                                          stream: _ctx.speaker.stream,
                                          muted: "",
                                          style: {"width":"100%","height":"100%","object-fit":"cover"}
                                        }, null, 8, ["stream"]))
                                      : (_openBlock(), _createElementBlock("div", {
                                          key: 1,
                                          class: "fit flex flex-center text-white text-subtitle1"
                                        }, _toDisplayString(_ctx.titleOf(_ctx.current)), 1))
                                  ], 8, ["onClick"]),
                                  (_ctx.call.stage.kind==='follow')
                                    ? (_openBlock(), _createElementBlock("div", {
                                        key: 0,
                                        class: "q-px-sm"
                                      }, [
                                        _createVNode(_component_m_call_presentation, { view: _ctx.current }, null, 8, ["view"])
                                      ]))
                                    : (_ctx.moquiCall().followPath(_ctx.$root.currentLinkUrl))
                                      ? (_openBlock(), _createBlock(_component_q_btn, {
                                          key: 1,
                                          flat: "",
                                          dense: "",
                                          icon: "sym_o_present_to_all",
                                          label: _ctx.t('Present this screen'),
                                          onClick: $event => (_ctx.moquiCall().requestPresentation('follow'))
                                        }, null, 8, ["label", "onClick"]))
                                      : _createCommentVNode("", true)
                                ], 64))
                              : _createCommentVNode("", true),
                            _createVNode(_component_q_card_actions, { class: "q-py-xs no-wrap" }, {
                              default: _withCtx(() => [
                                _createVNode(_component_q_btn, {
                                  flat: "",
                                  dense: "",
                                  "no-caps": "",
                                  class: "m-live-call-fold",
                                  icon: _ctx.folded ? 'sym_o_expand_less' : 'sym_o_expand_more',
                                  label: _ctx.elapsed,
                                  "aria-expanded": _ctx.folded ? 'false' : 'true',
                                  "aria-label": (_ctx.folded ? _ctx.t('Show the call') : _ctx.t('Fold the call')) + ': ' + _ctx.titleOf(_ctx.current),
                                  onClick: $event => (_ctx.call.smallFolded = !_ctx.folded)
                                }, null, 8, ["icon", "label", "aria-expanded", "aria-label", "onClick"]),
                                _createVNode(_component_q_space),
                                (!_ctx.call.settings.pushToTalk)
                                  ? (_openBlock(), _createBlock(_component_q_btn, {
                                      key: 0,
                                      flat: "",
                                      round: "",
                                      dense: "",
                                      icon: _ctx.call.muted ? 'sym_o_mic_off' : 'sym_o_mic',
                                      "aria-label": _ctx.t('Mute'),
                                      onClick: $event => {$event.stopPropagation(); _ctx.moquiCall().toggleMute()}
                                    }, null, 8, ["icon", "aria-label", "onClick"]))
                                  : (_openBlock(), _createBlock(_component_q_btn, {
                                      key: 1,
                                      flat: "",
                                      round: "",
                                      dense: "",
                                      color: _ctx.call.talking ? 'positive' : 'grey-8',
                                      icon: _ctx.call.talking ? 'sym_o_mic' : 'sym_o_mic_off',
                                      class: "m-call-talk",
                                      "aria-label": _ctx.t('Hold to talk'),
                                      "aria-pressed": _ctx.call.talking ? 'true' : 'false',
                                      onPointerdown: _withModifiers($event => (_ctx.moquiCall().talkDown()), ["stop"]),
                                      onPointerup: $event => (_ctx.moquiCall().talkUp()),
                                      onPointercancel: $event => (_ctx.moquiCall().talkUp()),
                                      onPointerleave: $event => (_ctx.moquiCall().talkUp()),
                                      onContextmenu: _withModifiers(() => {}, ["prevent"]),
                                      onClick: _withModifiers(() => {}, ["stop"])
                                    }, {
                                      default: _withCtx(() => [
                                        _createVNode(_component_q_tooltip, null, {
                                          default: _withCtx(() => [
                                            _createTextVNode(_toDisplayString(_ctx.call.talkHint ? _ctx.t('You are speaking: hold Space or this button to talk') : _ctx.t('Hold to talk (Space)')), 1)
                                          ]),
                                          _: 1
                                        }),
                                        (_ctx.call.talkHint)
                                          ? (_openBlock(), _createBlock(_component_q_badge, {
                                              key: 0,
                                              floating: "",
                                              color: "warning",
                                              rounded: "",
                                              class: "m-call-talk-hint"
                                            }))
                                          : _createCommentVNode("", true)
                                      ]),
                                      _: 1
                                    }, 8, ["color", "icon", "aria-label", "aria-pressed", "onPointerdown", "onPointerup", "onPointercancel", "onPointerleave", "onContextmenu", "onClick"])),
                                (!_ctx.folded || _ctx.hasVideo)
                                  ? (_openBlock(), _createBlock(_component_q_btn, {
                                      key: 2,
                                      flat: "",
                                      round: "",
                                      dense: "",
                                      icon: _ctx.hasVideo ? 'sym_o_videocam' : 'sym_o_videocam_off',
                                      "aria-label": _ctx.hasVideo ? _ctx.t('Turn off video') : _ctx.t('Turn on video'),
                                      onClick: $event => (_ctx.moquiCall().toggleVideo())
                                    }, null, 8, ["icon", "aria-label", "onClick"]))
                                  : _createCommentVNode("", true),
                                (_ctx.canPip && !_ctx.folded)
                                  ? (_openBlock(), _createBlock(_component_q_btn, {
                                      key: 3,
                                      flat: "",
                                      round: "",
                                      dense: "",
                                      icon: "sym_o_picture_in_picture_alt",
                                      "aria-label": _ctx.t('Picture in picture'),
                                      onClick: $event => (_ctx.moquiCall().openPip())
                                    }, null, 8, ["aria-label", "onClick"]))
                                  : _createCommentVNode("", true),
                                _createVNode(_component_q_btn, {
                                  flat: "",
                                  round: "",
                                  dense: "",
                                  color: "negative",
                                  icon: "sym_o_call_end",
                                  "aria-label": _ctx.t('Leave'),
                                  onClick: _ctx.leave
                                }, null, 8, ["aria-label", "onClick"])
                              ]),
                              _: 1
                            })
                          ]),
                          _: 1
                        }, 8, ["class", "style"])
                      ]),
                      _: 1
                    }, 8, ["offset"]))
                  : _createCommentVNode("", true)
              ]))
            }
        } },
        "m-call-guest": { hash: "59501cc1", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, createBlock: _createBlock, createVNode: _createVNode, createSlots: _createSlots, withKeys: _withKeys, renderList: _renderList, Fragment: _Fragment, normalizeStyle: _normalizeStyle } = Vue

            return function render(_ctx, _cache) {
              const _component_q_banner = _resolveComponent("q-banner")
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_m_call_video = _resolveComponent("m-call-video")
              const _component_q_input = _resolveComponent("q-input")
              const _component_q_spinner = _resolveComponent("q-spinner")
              const _component_m_call_presentation = _resolveComponent("m-call-presentation")
              const _component_m_call_audio = _resolveComponent("m-call-audio")
              const _component_q_toggle = _resolveComponent("q-toggle")

              return (_openBlock(), _createElementBlock("div", {
                class: "m-call-guest column q-gutter-md q-pa-md",
                style: {"max-width":"1100px","margin":"0 auto"}
              }, [
                _createElementVNode("div", null, [
                  _createElementVNode("div", { class: "text-h5" }, _toDisplayString(_ctx.link.name || _ctx.t('Call')), 1),
                  (_ctx.link.ownerName)
                    ? (_openBlock(), _createElementBlock("div", {
                        key: 0,
                        class: "text-caption m-muted"
                      }, _toDisplayString(_ctx.t('With')) + " " + _toDisplayString(_ctx.link.ownerName), 1))
                    : _createCommentVNode("", true)
                ]),
                (_ctx.error)
                  ? (_openBlock(), _createBlock(_component_q_banner, {
                      key: 0,
                      dense: "",
                      rounded: "",
                      class: "m-tonal text-negative"
                    }, {
                      default: _withCtx(() => [
                        _createTextVNode(_toDisplayString(_ctx.error), 1)
                      ]),
                      _: 1
                    }))
                  : _createCommentVNode("", true),
                (_ctx.recording)
                  ? (_openBlock(), _createBlock(_component_q_banner, {
                      key: 1,
                      dense: "",
                      rounded: "",
                      class: "m-tonal m-call-recording-notice"
                    }, _createSlots({
                      avatar: _withCtx(() => [
                        _createVNode(_component_q_icon, {
                          name: "sym_o_fiber_manual_record",
                          color: _ctx.recording.state === 'recording' ? 'negative' : 'warning'
                        }, null, 8, ["color"])
                      ]),
                      default: _withCtx(() => [
                        _createElementVNode("div", { class: "text-weight-medium" }, _toDisplayString(_ctx.moquiRecordingText(_ctx.recording)), 1),
                        _createTextVNode(_toDisplayString(_ctx.phase === 'lobby' || _ctx.phase === 'waiting' ? (_ctx.recording.ackRequired ? _ctx.t('This call is being recorded. Once you are in, you are asked to acknowledge it.') : _ctx.t('This call is being recorded. Joining it is consent.')) : _ctx.withdrawn ? _ctx.t('You withdrew your consent: the recording is paused while you are in the call.') : _ctx.needsAck ? _ctx.t('This call is being recorded. The recording waits until everyone in the call acknowledges.') : _ctx.t('This call is being recorded. Staying in the call is consent.')), 1)
                      ]),
                      _: 2
                    }, [
                      (_ctx.phase === 'in')
                        ? {
                            name: "action",
                            fn: _withCtx(() => [
                              (_ctx.needsAck || _ctx.withdrawn)
                                ? (_openBlock(), _createBlock(_component_q_btn, {
                                    key: 0,
                                    flat: "",
                                    "no-caps": "",
                                    color: "primary",
                                    label: _ctx.withdrawn ? _ctx.t('Consent again') : _ctx.t('Acknowledge'),
                                    onClick: $event => (_ctx.recAction('ackRecording'))
                                  }, null, 8, ["label", "onClick"]))
                                : _createCommentVNode("", true),
                              (!_ctx.withdrawn)
                                ? (_openBlock(), _createBlock(_component_q_btn, {
                                    key: 1,
                                    flat: "",
                                    "no-caps": "",
                                    color: "negative",
                                    label: _ctx.t('Withdraw consent'),
                                    onClick: $event => (_ctx.recAction('withdrawRecording'))
                                  }, null, 8, ["label", "onClick"]))
                                : _createCommentVNode("", true)
                            ]),
                            key: "0"
                          }
                        : undefined
                    ]), 1024))
                  : _createCommentVNode("", true),
                (_ctx.phase === 'lobby' || _ctx.phase === 'waiting')
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 2,
                      class: "row q-col-gutter-md"
                    }, [
                      _createElementVNode("div", { class: "col-12 col-md-7" }, [
                        _createElementVNode("div", { style: {"background":"#000","aspect-ratio":"16/9","border-radius":"8px","overflow":"hidden"} }, [
                          (_ctx.preview && _ctx.preview.getVideoTracks().length)
                            ? (_openBlock(), _createBlock(_component_m_call_video, {
                                key: 0,
                                stream: _ctx.preview,
                                muted: "",
                                mirror: "",
                                style: {"width":"100%","height":"100%","object-fit":"cover"}
                              }, null, 8, ["stream"]))
                            : (_openBlock(), _createElementBlock("div", {
                                key: 1,
                                class: "fit flex flex-center text-white"
                              }, _toDisplayString(_ctx.t('No camera or no permission for it')), 1))
                        ])
                      ]),
                      _createElementVNode("div", { class: "col-12 col-md-5 column q-gutter-sm" }, [
                        _createVNode(_component_q_input, {
                          modelValue: _ctx.name,
                          "onUpdate:modelValue": $event => ((_ctx.name) = $event),
                          outlined: "",
                          dense: "",
                          maxlength: "60",
                          label: _ctx.t('Your name'),
                          disable: _ctx.phase === 'waiting',
                          onKeyup: _withKeys(_ctx.join, ["enter"])
                        }, null, 8, ["modelValue", "onUpdate:modelValue", "label", "disable", "onKeyup"]),
                        (_ctx.link.encrypted)
                          ? (_openBlock(), _createBlock(_component_q_banner, {
                              key: 0,
                              dense: "",
                              rounded: "",
                              class: "m-tonal text-negative"
                            }, {
                              avatar: _withCtx(() => [
                                _createVNode(_component_q_icon, { name: "sym_o_lock" })
                              ]),
                              default: _withCtx(() => [
                                _createTextVNode(_toDisplayString(_ctx.t('This meeting is end-to-end encrypted: only people with an account can join it. Ask its host for another way in.')), 1)
                              ]),
                              _: 1
                            }))
                          : _createCommentVNode("", true),
                        (_ctx.phase === 'lobby')
                          ? (_openBlock(), _createBlock(_component_q_btn, {
                              key: 1,
                              unelevated: "",
                              color: "primary",
                              icon: "sym_o_call",
                              loading: _ctx.busy,
                              disable: !_ctx.name.trim() || !!_ctx.link.encrypted,
                              label: _ctx.link.policy === 'link' ? _ctx.t('Join') : _ctx.t('Ask to join'),
                              onClick: _ctx.join
                            }, null, 8, ["loading", "disable", "label", "onClick"]))
                          : _createCommentVNode("", true),
                        (_ctx.phase === 'waiting')
                          ? (_openBlock(), _createElementBlock("div", {
                              key: 2,
                              class: "row items-center q-gutter-sm"
                            }, [
                              _createVNode(_component_q_spinner, { size: "20px" }),
                              _createElementVNode("span", null, _toDisplayString(_ctx.t('Waiting for someone in the call to let you in')), 1)
                            ]))
                          : _createCommentVNode("", true)
                      ])
                    ]))
                  : _createCommentVNode("", true),
                (_ctx.phase === 'in')
                  ? (_openBlock(), _createBlock(_component_m_call_presentation, {
                      key: 3,
                      view: _ctx.call.calls[_ctx.callSessionId]
                    }, null, 8, ["view"]))
                  : _createCommentVNode("", true),
                (_ctx.phase === 'in')
                  ? (_openBlock(), _createElementBlock("div", { key: 4 }, [
                      _createElementVNode("div", {
                        style: _normalizeStyle(_ctx.gridStyle)
                      }, [
                        _createElementVNode("div", { style: {"position":"relative","background":"#000","aspect-ratio":"16/9","border-radius":"8px","overflow":"hidden"} }, [
                          (_ctx.call.localStream && _ctx.call.localStream.getVideoTracks().length && !_ctx.call.cameraOff)
                            ? (_openBlock(), _createBlock(_component_m_call_video, {
                                key: 0,
                                stream: _ctx.call.localStream,
                                muted: "",
                                mirror: "",
                                style: {"width":"100%","height":"100%","object-fit":"cover"}
                              }, null, 8, ["stream"]))
                            : (_openBlock(), _createElementBlock("div", {
                                key: 1,
                                class: "fit flex flex-center text-white"
                              }, _toDisplayString(_ctx.name), 1)),
                          _createElementVNode("div", { class: "absolute-bottom-left q-pa-xs text-white text-caption" }, _toDisplayString(_ctx.name), 1)
                        ]),
                        (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.remotes, (r) => {
                          return (_openBlock(), _createElementBlock("div", {
                            key: r.legId,
                            style: {"position":"relative","background":"#000","aspect-ratio":"16/9","border-radius":"8px","overflow":"hidden"}
                          }, [
                            (r.stream && r.stream.getVideoTracks().length && !r.cameraOff)
                              ? (_openBlock(), _createBlock(_component_m_call_video, {
                                  key: 0,
                                  stream: r.stream,
                                  muted: "",
                                  style: {"width":"100%","height":"100%","object-fit":"cover"}
                                }, null, 8, ["stream"]))
                              : (_openBlock(), _createElementBlock("div", {
                                  key: 1,
                                  class: "fit flex flex-center text-white"
                                }, _toDisplayString(r.name), 1)),
                            _createVNode(_component_m_call_audio, {
                              stream: r.stream,
                              "sink-id": _ctx.call.settings.audioOut
                            }, null, 8, ["stream", "sink-id"]),
                            _createVNode(_component_m_call_audio, {
                              stream: r.screen,
                              "sink-id": _ctx.call.settings.audioOut
                            }, null, 8, ["stream", "sink-id"]),
                            _createElementVNode("div", { class: "absolute-bottom-left q-pa-xs text-white text-caption" }, _toDisplayString(r.name), 1)
                          ]))
                        }), 128))
                      ], 4),
                      _createElementVNode("div", { class: "text-caption m-muted q-mt-xs" }, _toDisplayString(_ctx.people.map(p => p.displayName).join(', ')), 1),
                      (true && _ctx.call.captions.transcript)
                        ? (_openBlock(), _createBlock(_component_q_banner, {
                            key: 0,
                            dense: "",
                            rounded: "",
                            class: "m-tonal m-call-transcript-notice"
                          }, {
                            avatar: _withCtx(() => [
                              _createVNode(_component_q_icon, {
                                name: "sym_o_description",
                                color: "primary"
                              })
                            ]),
                            action: _withCtx(() => [
                              (_ctx.call.captions.transcript.ackRequired && !(_ctx.call.captions.myTranscript && _ctx.call.captions.myTranscript.acknowledged) || (_ctx.call.captions.myTranscript && _ctx.call.captions.myTranscript.withdrawn))
                                ? (_openBlock(), _createBlock(_component_q_btn, {
                                    key: 0,
                                    flat: "",
                                    "no-caps": "",
                                    color: "primary",
                                    class: "m-call-transcript-ack",
                                    label: _ctx.call.captions.myTranscript && _ctx.call.captions.myTranscript.withdrawn ? _ctx.t('Consent again') : _ctx.t('Acknowledge'),
                                    onClick: $event => (_ctx.moquiCall().transcriptAction('ackTranscript'))
                                  }, null, 8, ["label", "onClick"]))
                                : _createCommentVNode("", true),
                              (!(_ctx.call.captions.myTranscript && _ctx.call.captions.myTranscript.withdrawn))
                                ? (_openBlock(), _createBlock(_component_q_btn, {
                                    key: 1,
                                    flat: "",
                                    "no-caps": "",
                                    color: "negative",
                                    class: "m-call-transcript-withdraw",
                                    label: _ctx.t('Withdraw consent'),
                                    onClick: $event => (_ctx.moquiCall().transcriptAction('withdrawTranscript'))
                                  }, null, 8, ["label", "onClick"]))
                                : _createCommentVNode("", true)
                            ]),
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.moquiCall().transcriptText(_ctx.call.captions)), 1)
                            ]),
                            _: 1
                          }))
                        : _createCommentVNode("", true),
                      (true && (_ctx.call.captions.on || _ctx.call.captions.unavailable || _ctx.call.looks.length))
                        ? (_openBlock(), _createElementBlock("div", {
                            key: 1,
                            class: "m-call-captions q-pa-sm rounded-borders",
                            style: {"background":"rgba(0,0,0,.78)","color":"#fff"},
                            "aria-live": "polite"
                          }, [
                            (_ctx.call.captions.on || _ctx.call.captions.unavailable)
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 0,
                                  class: "text-caption",
                                  style: {"opacity":".85"}
                                }, [
                                  _createVNode(_component_q_icon, {
                                    name: "sym_o_closed_caption",
                                    class: "q-mr-xs"
                                  }),
                                  _createTextVNode(_toDisplayString(_ctx.captionNotice), 1)
                                ]))
                              : _createCommentVNode("", true),
                            (_ctx.call.captions.on && _ctx.call.captions.assistWatch)
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 1,
                                  class: "m-call-watch text-caption"
                                }, [
                                  _createVNode(_component_q_icon, {
                                    name: "sym_o_smart_display",
                                    class: "q-mr-xs"
                                  }),
                                  _createTextVNode(_toDisplayString(_ctx.t('Assist may watch: while it talks with someone it sees the shared screen, or the camera of who speaks')), 1),
                                  (_ctx.call.captions.watched)
                                    ? (_openBlock(), _createElementBlock("strong", {
                                        key: 0,
                                        class: "m-call-watched"
                                      }, _toDisplayString(' ' + (_ctx.call.captions.watched === 'screen' ? _ctx.t('It sees your screen now.') : _ctx.t('It sees your camera now.'))), 1))
                                    : _createCommentVNode("", true),
                                  (!_ctx.moquiCall().guest)
                                    ? (_openBlock(), _createBlock(_component_q_toggle, {
                                        key: 1,
                                        dense: "",
                                        dark: "",
                                        class: "m-call-my-watch q-ml-sm",
                                        "model-value": _ctx.call.captions.myWatch,
                                        label: _ctx.t('My camera and what I share too'),
                                        "onUpdate:modelValue": v => _ctx.moquiCall().allowWatch(v)
                                      }, null, 8, ["model-value", "label", "onUpdate:modelValue"]))
                                    : _createCommentVNode("", true)
                                ]))
                              : _createCommentVNode("", true),
                            (_ctx.call.captions.assistWith)
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 2,
                                  class: "m-call-assist-with text-caption"
                                }, [
                                  _createVNode(_component_q_icon, {
                                    name: "sym_o_graphic_eq",
                                    class: "q-mr-xs"
                                  }),
                                  _createTextVNode(_toDisplayString(_ctx.moquiCall().assistWithText()), 1)
                                ]))
                              : _createCommentVNode("", true),
                            (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.call.looks, (one) => {
                              return (_openBlock(), _createElementBlock("div", {
                                key: one.id,
                                class: "m-call-look text-caption"
                              }, [
                                _createVNode(_component_q_icon, {
                                  name: "sym_o_visibility",
                                  class: "q-mr-xs"
                                }),
                                _createTextVNode(_toDisplayString(_ctx.moquiCall().lookText(one)), 1)
                              ]))
                            }), 128)),
                            (_ctx.call.captions.unavailable)
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 3,
                                  class: "text-caption text-warning"
                                }, [
                                  _createVNode(_component_q_icon, {
                                    name: "sym_o_warning",
                                    class: "q-mr-xs"
                                  }),
                                  _createTextVNode(_toDisplayString(_ctx.t('Captions are unavailable')) + ": " + _toDisplayString(_ctx.call.captions.unavailable), 1)
                                ]))
                              : _createCommentVNode("", true),
                            (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.call.captions.lines, (line) => {
                              return (_openBlock(), _createElementBlock("div", {
                                key: line.key,
                                class: "text-body2"
                              }, [
                                _createElementVNode("span", { class: "text-weight-bold" }, _toDisplayString(line.name) + ":", 1),
                                _createTextVNode(),
                                _createElementVNode("span", {
                                  style: _normalizeStyle(line.gap ? 'opacity:.6' : '')
                                }, _toDisplayString(line.text), 5)
                              ]))
                            }), 128))
                          ]))
                        : _createCommentVNode("", true),
                      _createElementVNode("div", { class: "row justify-center q-gutter-sm q-mt-sm" }, [
                        _createVNode(_component_q_btn, {
                          round: "",
                          unelevated: "",
                          color: _ctx.call.muted ? 'negative' : 'grey-8',
                          icon: _ctx.call.muted ? 'sym_o_mic_off' : 'sym_o_mic',
                          "aria-label": _ctx.t('Mute'),
                          onClick: $event => (_ctx.moquiCall().toggleMute())
                        }, null, 8, ["color", "icon", "aria-label", "onClick"]),
                        _createVNode(_component_q_btn, {
                          round: "",
                          unelevated: "",
                          color: _ctx.call.cameraOff ? 'negative' : 'grey-8',
                          icon: _ctx.call.cameraOff ? 'sym_o_videocam_off' : 'sym_o_videocam',
                          "aria-label": _ctx.t('Camera'),
                          onClick: $event => (_ctx.moquiCall().toggleCamera())
                        }, null, 8, ["color", "icon", "aria-label", "onClick"]),
                        _createVNode(_component_q_btn, {
                          round: "",
                          unelevated: "",
                          color: _ctx.call.hand ? 'warning' : 'grey-8',
                          icon: "sym_o_back_hand",
                          "aria-label": _ctx.t('Raise your hand'),
                          onClick: $event => (_ctx.moquiCall().toggleHand())
                        }, null, 8, ["color", "aria-label", "onClick"]),
                        _createVNode(_component_q_btn, {
                          round: "",
                          unelevated: "",
                          color: "negative",
                          icon: "sym_o_call_end",
                          "aria-label": _ctx.t('Leave'),
                          onClick: _ctx.leave
                        }, null, 8, ["aria-label", "onClick"])
                      ])
                    ]))
                  : _createCommentVNode("", true),
                (_ctx.phase === 'denied')
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 5,
                      class: "text-subtitle1"
                    }, _toDisplayString(_ctx.t('You were not let in to this call.')), 1))
                  : _createCommentVNode("", true),
                (_ctx.phase === 'ended')
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 6,
                      class: "text-subtitle1"
                    }, _toDisplayString(_ctx.t('The call has ended for you.')), 1))
                  : _createCommentVNode("", true),
                (_ctx.phase === 'left')
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 7,
                      class: "text-subtitle1"
                    }, _toDisplayString(_ctx.t('You left the call.')), 1))
                  : _createCommentVNode("", true)
              ]))
            }
        } },
        "m-call-network": { hash: "2b2ec306", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, createVNode: _createVNode, normalizeClass: _normalizeClass, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode } = Vue

            return function render(_ctx, _cache) {
              const _component_q_tooltip = _resolveComponent("q-tooltip")
              const _component_q_icon = _resolveComponent("q-icon")

              return (_openBlock(), _createElementBlock("span", {
                class: "m-call-network row items-center no-wrap q-gutter-xs",
                role: "status",
                "aria-live": "polite"
              }, [
                _createVNode(_component_q_icon, {
                  name: _ctx.icon,
                  color: _ctx.color,
                  size: "20px",
                  "aria-label": _ctx.levelText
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
                }, 8, ["name", "color", "aria-label"]),
                (_ctx.label)
                  ? (_openBlock(), _createElementBlock("span", {
                      key: 0,
                      class: _normalizeClass(["text-caption", _ctx.net.weak && !_ctx.reconnecting ? 'text-negative' : 'text-warning'])
                    }, _toDisplayString(_ctx.label), 3))
                  : _createCommentVNode("", true)
              ]))
            }
        } },
        "m-call-presentation": { hash: "cd144120", make: function (Vue) {
            const { toDisplayString: _toDisplayString, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, resolveComponent: _resolveComponent, createBlock: _createBlock, renderList: _renderList, Fragment: _Fragment, createTextVNode: _createTextVNode, withCtx: _withCtx, createVNode: _createVNode, resolveDirective: _resolveDirective, withDirectives: _withDirectives, normalizeClass: _normalizeClass, createElementVNode: _createElementVNode, resolveDynamicComponent: _resolveDynamicComponent, mergeProps: _mergeProps, withModifiers: _withModifiers, vModelSelect: _vModelSelect, vModelText: _vModelText, normalizeStyle: _normalizeStyle } = Vue

            return function render(_ctx, _cache) {
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_btn_dropdown = _resolveComponent("q-btn-dropdown")
              const _component_m_call_video = _resolveComponent("m-call-video")
              const _component_q_toggle = _resolveComponent("q-toggle")
              const _component_m_whiteboard = _resolveComponent("m-whiteboard")
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_input = _resolveComponent("q-input")
              const _component_q_card_section = _resolveComponent("q-card-section")
              const _component_q_card_actions = _resolveComponent("q-card-actions")
              const _component_q_card = _resolveComponent("q-card")
              const _component_q_dialog = _resolveComponent("q-dialog")
              const _component_q_chip = _resolveComponent("q-chip")
              const _component_m_ink_layer = _resolveComponent("m-ink-layer")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_openBlock(), _createElementBlock("section", { class: "m-call-presentation q-mb-xs" }, [
                _createElementVNode("div", { class: "row items-center q-gutter-xs" }, [
                  (_ctx.sharing && (!_ctx.mine || _ctx.call.sharing))
                    ? (_openBlock(), _createElementBlock("span", {
                        key: 0,
                        role: "status",
                        class: "text-subtitle2"
                      }, _toDisplayString(_ctx.presenter), 1))
                    : _createCommentVNode("", true),
                  (_ctx.sharing && !_ctx.browserStage && (_ctx.host || _ctx.mine))
                    ? (_openBlock(), _createBlock(_component_q_btn, {
                        key: 1,
                        flat: "",
                        dense: "",
                        color: "negative",
                        label: _ctx.mine && !_ctx.call.sharing ? _ctx.t('Cancel') : _ctx.t('Stop sharing'),
                        onClick: $event => (_ctx.mine ? _ctx.stop() : _ctx.command('stop',{previousLegId:_ctx.owner}))
                      }, null, 8, ["label", "onClick"]))
                    : _createCommentVNode("", true),
                  (_ctx.browserStage && _ctx.host)
                    ? (_openBlock(), _createBlock(_component_q_btn, {
                        key: 2,
                        flat: "",
                        dense: "",
                        color: "negative",
                        label: _ctx.t('Stop presentation'),
                        onClick: $event => (_ctx.command('stop',{previousLegId:_ctx.owner}))
                      }, null, 8, ["label", "onClick"]))
                    : _createCommentVNode("", true),
                  (_ctx.browserStage && _ctx.call.presenterPage && !_ctx.guest)
                    ? (_openBlock(), _createBlock(_component_q_btn, {
                        key: 3,
                        flat: "",
                        dense: "",
                        icon: "sym_o_open_in_new",
                        label: _ctx.t('Open in my view'),
                        onClick: _ctx.openPresenterPage
                      }, null, 8, ["label", "onClick"]))
                    : _createCommentVNode("", true),
                  (_openBlock(), _createBlock(_resolveDynamicComponent(_ctx.folded ? 'q-btn-dropdown' : 'div'), _mergeProps({
                    class: ["m-call-present", {'row items-center q-gutter-xs':!_ctx.folded}]
                  }, _ctx.folded ? {flat:true,dense:true,noCaps:true,icon:'sym_o_present_to_all',label:_ctx.t('Present')} : {}), {
                    default: _withCtx(() => [
                      _createElementVNode("div", {
                        class: _normalizeClass(_ctx.folded ? 'column items-start q-pa-xs' : 'contents')
                      }, [
                        (_ctx.eligible && !(_ctx.mine && _ctx.followStage))
                          ? (_openBlock(), _createBlock(_component_q_btn, {
                              key: 0,
                              flat: "",
                              dense: "",
                              icon: "sym_o_present_to_all",
                              disable: !_ctx.host && _ctx.call.shareMode==='CsmHosts',
                              label: _ctx.t('Present this screen'),
                              onClick: $event => (_ctx.ask('follow'))
                            }, null, 8, ["disable", "label", "onClick"]))
                          : _createCommentVNode("", true),
                        (!_ctx.guest)
                          ? (_openBlock(), _createBlock(_component_q_btn, {
                              key: 1,
                              flat: "",
                              dense: "",
                              icon: "sym_o_draw",
                              disable: !_ctx.host && _ctx.call.shareMode==='CsmHosts',
                              label: _ctx.t('Whiteboard'),
                              onClick: _ctx.boardPicker
                            }, null, 8, ["disable", "label", "onClick"]))
                          : _createCommentVNode("", true),
                        (_ctx.supported && (!_ctx.mine || (_ctx.boardId && !_ctx.call.sharing)) && !_ctx.asking)
                          ? (_openBlock(), _createBlock(_component_q_btn, {
                              key: 2,
                              flat: "",
                              dense: "",
                              icon: "sym_o_present_to_all",
                              disable: (!_ctx.host && _ctx.call.shareMode === 'CsmHosts') || (_ctx.native && !!_ctx.view?.e2ee && !_ctx.sealable) || _ctx.call.picking,
                              title: _ctx.native && _ctx.view?.e2ee && !_ctx.sealable ? _ctx.t('Sharing the phone screen in an end-to-end encrypted call needs a newer app') : undefined,
                              label: _ctx.t('Share the screen'),
                              onClick: $event => (_ctx.native ? _ctx.shareNative() : _ctx.ask())
                            }, null, 8, ["disable", "title", "label", "onClick"]))
                          : _createCommentVNode("", true),
                        (_ctx.asking)
                          ? (_openBlock(), _createBlock(_component_q_btn, {
                              key: 3,
                              flat: "",
                              dense: "",
                              label: _ctx.t('Cancel presentation request'),
                              onClick: $event => (_ctx.call.screenLegId ? _ctx.stop() : _ctx.command('lower'))
                            }, null, 8, ["label", "onClick"]))
                          : _createCommentVNode("", true),
                        (_ctx.host)
                          ? (_openBlock(), _createBlock(_component_q_btn_dropdown, {
                              key: 4,
                              flat: "",
                              dense: "",
                              label: _ctx.t('Who can present')
                            }, {
                              default: _withCtx(() => [
                                _createVNode(_component_q_list, { dense: "" }, {
                                  default: _withCtx(() => [
                                    (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.modes, (mode) => {
                                      return _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                        key: mode.value,
                                        clickable: "",
                                        active: _ctx.call.shareMode===mode.value,
                                        onClick: $event => (_ctx.setMode(mode.value))
                                      }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_item_section, null, {
                                            default: _withCtx(() => [
                                              _createTextVNode(_toDisplayString(mode.label), 1)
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
                              ]),
                              _: 1
                            }, 8, ["label"]))
                          : _createCommentVNode("", true)
                      ], 2)
                    ]),
                    _: 1
                  }, 16, ["class"]))
                ]),
                (_ctx.followStage)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 0,
                      class: "m-screen-follow row items-center q-gutter-xs"
                    }, [
                      _createElementVNode("span", { role: "status" }, _toDisplayString(_ctx.call.followDenied ? _ctx.t('{name} is on a screen you cannot open').replace('{name}',_ctx.name(_ctx.owner)) : _ctx.presenter), 1),
                      (_ctx.host || _ctx.mine)
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 0,
                            dense: "",
                            flat: "",
                            label: _ctx.t('End screen presentation'),
                            onClick: $event => (_ctx.command('stop',{previousLegId:_ctx.owner}))
                          }, null, 8, ["label", "onClick"]))
                        : _createCommentVNode("", true),
                      (!_ctx.guest && !_ctx.mine)
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 1,
                            dense: "",
                            flat: "",
                            label: _ctx.call.following?_ctx.t('Stop following'):_ctx.t('Follow again'),
                            onClick: $event => (_ctx.setFollowing(!_ctx.call.following))
                          }, null, 8, ["label", "onClick"]))
                        : _createCommentVNode("", true),
                      (_ctx.mine && _ctx.supported && !_ctx.call.sharing)
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 2,
                            dense: "",
                            flat: "",
                            disable: _ctx.call.picking,
                            label: _ctx.t('Share this tab with guests'),
                            onClick: $event => (_ctx.capture('tab',false))
                          }, null, 8, ["disable", "label", "onClick"]))
                        : _createCommentVNode("", true),
                      (_ctx.mine && _ctx.call.sharing)
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 3,
                            dense: "",
                            flat: "",
                            label: _ctx.t('Stop guest video'),
                            onClick: $event => (_ctx.stop(false))
                          }, null, 8, ["label", "onClick"]))
                        : _createCommentVNode("", true),
                      (_ctx.guest && _ctx.stream)
                        ? (_openBlock(), _createBlock(_component_m_call_video, {
                            key: 4,
                            stream: _ctx.stream,
                            muted: "",
                            class: "full-width",
                            style: {"max-height":"52dvh","object-fit":"contain"}
                          }, null, 8, ["stream"]))
                        : (_ctx.guest)
                          ? (_openBlock(), _createElementBlock("span", { key: 5 }, _toDisplayString(_ctx.t('Waiting for the presenter to share this tab')), 1))
                          : _createCommentVNode("", true)
                    ]))
                  : _createCommentVNode("", true),
                (_ctx.boardId)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 1,
                      class: "m-meeting-board"
                    }, [
                      _createElementVNode("div", { class: "row items-center q-gutter-xs" }, [
                        _createElementVNode("span", {
                          role: "status",
                          class: "text-subtitle2"
                        }, _toDisplayString(_ctx.boardPresenter), 1),
                        (!_ctx.mine)
                          ? (_openBlock(), _createBlock(_component_q_btn, {
                              key: 0,
                              dense: "",
                              flat: "",
                              label: _ctx.followBoard?_ctx.t('Stop following'):_ctx.t('Follow again'),
                              onClick: $event => (_ctx.followBoard=!_ctx.followBoard)
                            }, null, 8, ["label", "onClick"]))
                          : _createCommentVNode("", true),
                        (_ctx.mine && _ctx.call.sharing)
                          ? (_openBlock(), _createBlock(_component_q_btn, {
                              key: 1,
                              dense: "",
                              flat: "",
                              label: _ctx.t('Switch to screen'),
                              onClick: $event => (_ctx.ask('screen'))
                            }, null, 8, ["label", "onClick"]))
                          : _createCommentVNode("", true),
                        (_ctx.mine || _ctx.host)
                          ? (_openBlock(), _createBlock(_component_q_btn, {
                              key: 2,
                              dense: "",
                              flat: "",
                              label: _ctx.t('Close board'),
                              onClick: $event => (_ctx.command('stop',{previousLegId:_ctx.owner}))
                            }, null, 8, ["label", "onClick"]))
                          : _createCommentVNode("", true),
                        (_ctx.host)
                          ? (_openBlock(), _createBlock(_component_q_btn_dropdown, {
                              key: 3,
                              dense: "",
                              flat: "",
                              label: _ctx.t('Who can draw')
                            }, {
                              default: _withCtx(() => [
                                _createVNode(_component_q_list, { dense: "" }, {
                                  default: _withCtx(() => [
                                    _createVNode(_component_q_item, null, {
                                      default: _withCtx(() => [
                                        _createVNode(_component_q_toggle, {
                                          label: _ctx.t('Members'),
                                          "model-value": _ctx.call.stage.memberCanEdit!==false,
                                          "onUpdate:modelValue": v=>_ctx.drawing('memberCanEdit',v)
                                        }, null, 8, ["label", "model-value", "onUpdate:modelValue"])
                                      ]),
                                      _: 1
                                    }),
                                    _createVNode(_component_q_item, null, {
                                      default: _withCtx(() => [
                                        _createVNode(_component_q_toggle, {
                                          label: _ctx.t('Guests'),
                                          "model-value": _ctx.call.stage.guestCanEdit!==false,
                                          "onUpdate:modelValue": v=>_ctx.drawing('guestCanEdit',v)
                                        }, null, 8, ["label", "model-value", "onUpdate:modelValue"])
                                      ]),
                                      _: 1
                                    })
                                  ]),
                                  _: 1
                                })
                              ]),
                              _: 1
                            }, 8, ["label"]))
                          : _createCommentVNode("", true)
                      ]),
                      (_ctx.view && _ctx.view.e2ee)
                        ? (_openBlock(), _createElementBlock("p", {
                            key: 0,
                            class: "text-caption"
                          }, _toDisplayString(_ctx.t('Not end-to-end encrypted: the server stores this board')), 1))
                        : _createCommentVNode("", true),
                      (_openBlock(), _createBlock(_component_m_whiteboard, {
                        key: _ctx.boardId,
                        ref: "stageBoard",
                        stage: "",
                        "wiki-page-id": _ctx.boardId,
                        "leg-id": _ctx.call.legId,
                        "meeting-id": _ctx.call.current,
                        "read-only": _ctx.guest ? _ctx.call.stage.guestCanEdit===false : _ctx.call.stage.memberCanEdit===false,
                        "socket-client": _ctx.boardClient(),
                        "guest-files": _ctx.guest ? _ctx.guest.files : null,
                        "user-name": _ctx.guest ? _ctx.guest.name : undefined,
                        "files-url": _ctx.boardFileUrl(),
                        "upload-url": _ctx.boardUploadUrl(),
                        follow: !_ctx.mine && _ctx.followBoard ? _ctx.owner : undefined,
                        onUnfollow: $event => (_ctx.followBoard=false)
                      }, null, 8, ["wiki-page-id", "leg-id", "meeting-id", "read-only", "socket-client", "guest-files", "user-name", "files-url", "upload-url", "follow", "onUnfollow"]))
                    ]))
                  : _createCommentVNode("", true),
                _createVNode(_component_q_dialog, {
                  modelValue: _ctx.picker,
                  "onUpdate:modelValue": $event => ((_ctx.picker) = $event)
                }, {
                  default: _withCtx(() => [
                    _createVNode(_component_q_card, { style: {"width":"min(30rem,95vw)"} }, {
                      default: _withCtx(() => [
                        _createVNode(_component_q_card_section, null, {
                          default: _withCtx(() => [
                            _createElementVNode("h2", { class: "text-h6 q-my-none" }, _toDisplayString(_ctx.t('Meeting boards')), 1),
                            (_ctx.view && _ctx.view.e2ee)
                              ? (_openBlock(), _createElementBlock("p", {
                                  key: 0,
                                  class: "text-caption"
                                }, _toDisplayString(_ctx.t('Not end-to-end encrypted: the server stores this board')), 1))
                              : _createCommentVNode("", true),
                            _createVNode(_component_q_list, { dense: "" }, {
                              default: _withCtx(() => [
                                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.boardList, (b) => {
                                  return (_openBlock(), _createBlock(_component_q_item, {
                                    key: b.wikiPageId,
                                    clickable: "",
                                    onClick: $event => {_ctx.selectedBoard=b.wikiPageId;_ctx.showBoard(false)}
                                  }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_item_section, { avatar: "" }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_icon, { name: "sym_o_draw" })
                                        ]),
                                        _: 1
                                      }),
                                      _createVNode(_component_q_item_section, null, {
                                        default: _withCtx(() => [
                                          _createTextVNode(_toDisplayString(b.title), 1)
                                        ]),
                                        _: 2
                                      }, 1024)
                                    ]),
                                    _: 2
                                  }, 1032, ["onClick"]))
                                }), 128))
                              ]),
                              _: 1
                            }),
                            _createElementVNode("form", {
                              class: "row q-gutter-xs q-mt-sm",
                              onSubmit: _withModifiers($event => (_ctx.showBoard(false)), ["prevent"])
                            }, [
                              _createVNode(_component_q_input, {
                                dense: "",
                                outlined: "",
                                class: "col",
                                modelValue: _ctx.selectedBoard,
                                "onUpdate:modelValue": $event => ((_ctx.selectedBoard) = $event),
                                label: _ctx.t('Existing board ID')
                              }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                              _createVNode(_component_q_btn, {
                                flat: "",
                                label: _ctx.t('Present board'),
                                type: "submit",
                                disable: !_ctx.selectedBoard.trim() || _ctx.boardBusy
                              }, null, 8, ["label", "disable"])
                            ], 40, ["onSubmit"]),
                            (_ctx.boardCanCreate)
                              ? (_openBlock(), _createElementBlock("form", {
                                  key: 1,
                                  class: "row q-gutter-xs q-mt-sm",
                                  onSubmit: _withModifiers($event => (_ctx.showBoard(true)), ["prevent"])
                                }, [
                                  _createVNode(_component_q_input, {
                                    dense: "",
                                    outlined: "",
                                    class: "col",
                                    modelValue: _ctx.boardName,
                                    "onUpdate:modelValue": $event => ((_ctx.boardName) = $event),
                                    label: _ctx.t('Board name')
                                  }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                                  _createVNode(_component_q_btn, {
                                    color: "primary",
                                    unelevated: "",
                                    type: "submit",
                                    label: _ctx.t('New board'),
                                    disable: !_ctx.boardName.trim() || _ctx.boardBusy
                                  }, null, 8, ["label", "disable"])
                                ], 40, ["onSubmit"]))
                              : _createCommentVNode("", true)
                          ]),
                          _: 1
                        }),
                        _createVNode(_component_q_card_actions, { align: "right" }, {
                          default: _withCtx(() => [
                            _withDirectives(_createVNode(_component_q_btn, {
                              flat: "",
                              label: _ctx.t('Close')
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
                }, 8, ["modelValue", "onUpdate:modelValue"]),
                (_ctx.host)
                  ? (_openBlock(true), _createElementBlock(_Fragment, { key: 2 }, _renderList(_ctx.pending, (leg) => {
                      return (_openBlock(), _createElementBlock("div", {
                        key: leg,
                        class: "row items-center q-gutter-xs"
                      }, [
                        _createElementVNode("span", null, _toDisplayString(_ctx.t('{name} wants to present').replace('{name}',_ctx.name(leg))), 1),
                        _createVNode(_component_q_btn, {
                          flat: "",
                          dense: "",
                          label: _ctx.t('Allow'),
                          onClick: $event => (_ctx.command('approve',{targetLegId:leg}))
                        }, null, 8, ["label", "onClick"]),
                        _createVNode(_component_q_btn, {
                          flat: "",
                          dense: "",
                          label: _ctx.t('Decline'),
                          onClick: $event => (_ctx.command('lower',{targetLegId:leg}))
                        }, null, 8, ["label", "onClick"])
                      ]))
                    }), 128))
                  : _createCommentVNode("", true),
                (_ctx.sharing && _ctx.mine && _ctx.call.capture?.surface === 'phone')
                  ? (_openBlock(), _createElementBlock("p", {
                      key: 3,
                      class: "text-caption"
                    }, _toDisplayString(_ctx.t('Your phone screen is shared. Stop sharing here or from the notification.')), 1))
                  : _createCommentVNode("", true),
                (_ctx.sharing && _ctx.mine && !_ctx.call.sharing && !_ctx.native)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 4,
                      class: "row items-center q-gutter-xs"
                    }, [
                      _createVNode(_component_q_toggle, {
                        modelValue: _ctx.motion,
                        "onUpdate:modelValue": $event => ((_ctx.motion) = $event),
                        label: _ctx.motion?_ctx.t('Optimize for video'):_ctx.t('Optimize for text')
                      }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                      _createVNode(_component_q_btn, {
                        unelevated: "",
                        color: "primary",
                        disable: _ctx.call.picking,
                        label: _ctx.t('This tab'),
                        onClick: $event => (_ctx.capture('tab',_ctx.motion))
                      }, null, 8, ["disable", "label", "onClick"]),
                      _createVNode(_component_q_btn, {
                        outline: "",
                        disable: _ctx.call.picking,
                        label: _ctx.t('A window or screen'),
                        onClick: $event => (_ctx.capture('window',_ctx.motion))
                      }, null, 8, ["disable", "label", "onClick"])
                    ]))
                  : _createCommentVNode("", true),
                (_ctx.sharing && _ctx.call.stage.assistLook && _ctx.call.captions.assist)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 5,
                      class: "m-call-look-switch q-py-xs"
                    }, [
                      (_ctx.mine)
                        ? (_openBlock(), _createElementBlock(_Fragment, { key: 0 }, [
                            _createVNode(_component_q_toggle, {
                              dense: "",
                              "model-value": _ctx.call.stage.assistLook==='on' && !_ctx.call.lookOff,
                              label: _ctx.t('Assist may look at what I share when someone asks it'),
                              "onUpdate:modelValue": _ctx.setLook
                            }, null, 8, ["model-value", "label", "onUpdate:modelValue"]),
                            _createElementVNode("p", { class: "text-caption q-mb-none" }, _toDisplayString(_ctx.t('It gets one picture each time, as your screen is then, and everyone in the call is told. Mind what you show: in a window of this app too, the picture has the parts that Assist is otherwise kept from.')), 1)
                          ], 64))
                        : (_openBlock(), _createElementBlock("span", {
                            key: 1,
                            class: "text-caption"
                          }, [
                            _createVNode(_component_q_icon, {
                              name: _ctx.call.stage.assistLook==='on'?'sym_o_visibility':'sym_o_visibility_off',
                              class: "q-mr-xs"
                            }, null, 8, ["name"]),
                            _createTextVNode(_toDisplayString(_ctx.call.stage.assistLook==='on' ? _ctx.t('Assist may look at this screen when someone asks it') : _ctx.t('Assist does not look at this screen')), 1)
                          ]))
                    ]))
                  : _createCommentVNode("", true),
                (_ctx.browserStage)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 6,
                      role: "status",
                      class: "m-call-presenter-banner row items-center q-gutter-xs text-caption"
                    }, [
                      _createVNode(_component_q_icon, { name: "sym_o_smart_toy" }),
                      _createElementVNode("span", null, _toDisplayString(_ctx.presenterBanner), 1),
                      (_ctx.presenterPaused)
                        ? (_openBlock(), _createBlock(_component_q_chip, {
                            key: 0,
                            dense: "",
                            square: "",
                            color: "warning",
                            "text-color": "black"
                          }, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.t('Paused')), 1)
                            ]),
                            _: 1
                          }))
                        : _createCommentVNode("", true)
                    ]))
                  : _createCommentVNode("", true),
                (_ctx.guestHidden)
                  ? (_openBlock(), _createElementBlock("p", {
                      key: 7,
                      class: "text-caption"
                    }, _toDisplayString(_ctx.t('The host has not shared the presenter with guests')), 1))
                  : _createCommentVNode("", true),
                (_ctx.sharing && _ctx.stream)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 8,
                      class: "row items-center q-gutter-xs m-stage-ink-tools"
                    }, [
                      (_ctx.mine || _ctx.host)
                        ? (_openBlock(), _createBlock(_component_q_btn_dropdown, {
                            key: 0,
                            dense: "",
                            flat: "",
                            label: _ctx.t('Annotation permissions')
                          }, {
                            default: _withCtx(() => [
                              _createVNode(_component_q_list, { dense: "" }, {
                                default: _withCtx(() => [
                                  (_openBlock(), _createElementBlock(_Fragment, null, _renderList(['off','hosts','everyone'], (mode) => {
                                    return _withDirectives((_openBlock(), _createBlock(_component_q_item, {
                                      key: mode,
                                      clickable: "",
                                      active: (_ctx.call.stage.inkMode || 'off')===mode,
                                      onClick: $event => (_ctx.command('inkMode',{mode}))
                                    }, {
                                      default: _withCtx(() => [
                                        _createVNode(_component_q_item_section, null, {
                                          default: _withCtx(() => [
                                            _createTextVNode(_toDisplayString(_ctx.t({off:'Off',hosts:'Hosts',everyone:'Everyone'}[mode])), 1)
                                          ]),
                                          _: 2
                                        }, 1024)
                                      ]),
                                      _: 2
                                    }, 1032, ["active", "onClick"])), [
                                      [_directive_close_popup]
                                    ])
                                  }), 64))
                                ]),
                                _: 1
                              })
                            ]),
                            _: 1
                          }, 8, ["label"]))
                        : _createCommentVNode("", true),
                      (_ctx.inkAllowed)
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 1,
                            dense: "",
                            flat: "",
                            icon: "sym_o_edit",
                            label: _ctx.annotating?_ctx.t('Finish drawing'):_ctx.t('Annotate'),
                            onClick: $event => (_ctx.annotating=!_ctx.annotating)
                          }, null, 8, ["label", "onClick"]))
                        : _createCommentVNode("", true),
                      (_ctx.inkAllowed && _ctx.annotating)
                        ? (_openBlock(), _createElementBlock(_Fragment, { key: 2 }, [
                            _withDirectives(_createElementVNode("select", {
                              "onUpdate:modelValue": $event => ((_ctx.inkTool) = $event),
                              "aria-label": _ctx.t('Drawing tool')
                            }, [
                              (_openBlock(), _createElementBlock(_Fragment, null, _renderList(['draw','line','rectangle','ellipse','laser'], (tool) => {
                                return _createElementVNode("option", {
                                  key: tool,
                                  value: tool
                                }, _toDisplayString(_ctx.t(tool)), 9, ["value"])
                              }), 64))
                            ], 8, ["onUpdate:modelValue", "aria-label"]), [
                              [_vModelSelect, _ctx.inkTool]
                            ]),
                            _withDirectives(_createElementVNode("input", {
                              type: "color",
                              "onUpdate:modelValue": $event => ((_ctx.inkColor) = $event),
                              "aria-label": _ctx.t('Ink color')
                            }, null, 8, ["onUpdate:modelValue", "aria-label"]), [
                              [_vModelText, _ctx.inkColor]
                            ]),
                            _createVNode(_component_q_toggle, {
                              dense: "",
                              modelValue: _ctx.inkPin,
                              "onUpdate:modelValue": $event => ((_ctx.inkPin) = $event),
                              label: _ctx.t('Pin new strokes')
                            }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                            _createVNode(_component_q_btn, {
                              dense: "",
                              flat: "",
                              disable: !_ctx.call.inkStrokes.some(s=>!s.pinned && s.kind!=='laser'),
                              label: _ctx.t('Pin last stroke'),
                              onClick: $event => (_ctx.drawInk('pin',{strokeId:_ctx.call.inkStrokes.filter(s=>!s.pinned && s.kind!=='laser').at(-1).id}))
                            }, null, 8, ["disable", "label", "onClick"])
                          ], 64))
                        : _createCommentVNode("", true),
                      (_ctx.mine || _ctx.host)
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 3,
                            dense: "",
                            flat: "",
                            disable: !_ctx.call.inkStrokes.length,
                            label: _ctx.t('Clear ink'),
                            onClick: $event => (_ctx.drawInk('clear'))
                          }, null, 8, ["disable", "label", "onClick"]))
                        : _createCommentVNode("", true),
                      (!_ctx.guest)
                        ? (_openBlock(), _createBlock(_component_q_btn, {
                            key: 4,
                            dense: "",
                            flat: "",
                            icon: "sym_o_camera_alt",
                            label: _ctx.t('Snapshot to board'),
                            onClick: _ctx.snapshot
                          }, null, 8, ["label", "onClick"]))
                        : _createCommentVNode("", true)
                    ]))
                  : _createCommentVNode("", true),
                (_ctx.sharing && _ctx.stream && !_ctx.guestHidden)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 9,
                      ref: "viewport",
                      class: _normalizeClass(["m-present-viewport relative-position", {'m-present-preview':_ctx.mine}]),
                      style: _normalizeStyle({height:_ctx.mine?'8rem':_ctx.landscape?'calc(100dvh - 3rem)':'min(58dvh,48rem)',maxWidth:_ctx.mine?'15rem':'100%',background:'#121212',borderRadius:'8px',overflow:'hidden',touchAction:'none'}),
                      onWheel: _ctx.wheel,
                      onPointerdown: $event => (_ctx.pointer($event,'start')),
                      onPointermove: $event => (_ctx.pointer($event,'move')),
                      onPointerup: $event => (_ctx.pointer($event,'end')),
                      onPointercancel: $event => (_ctx.pointer($event,'end'))
                    }, [
                      _createElementVNode("div", {
                        class: "relative-position",
                        style: _normalizeStyle({width:'100%',height:'100%',transform:'translate('+_ctx.x+'px,'+_ctx.y+'px) scale('+_ctx.scale+')'})
                      }, [
                        _createVNode(_component_m_call_video, {
                          stream: _ctx.stream,
                          muted: "",
                          style: {"width":"100%","height":"100%","object-fit":"contain"}
                        }, null, 8, ["stream"]),
                        _createVNode(_component_m_ink_layer, {
                          active: _ctx.inkAllowed && _ctx.annotating,
                          strokes: _ctx.call.inkStrokes,
                          "hidden-echo": _ctx.call.stage.inkEmbedded,
                          tool: _ctx.inkTool,
                          color: _ctx.inkColor,
                          pin: _ctx.inkPin,
                          onStroke: s=>_ctx.drawInk('stroke',{stroke:s})
                        }, null, 8, ["active", "strokes", "hidden-echo", "tool", "color", "pin", "onStroke"])
                      ], 4)
                    ], 46, ["onWheel", "onPointerdown", "onPointermove", "onPointerup", "onPointercancel"]))
                  : _createCommentVNode("", true),
                (_ctx.sharing && _ctx.stream && !_ctx.mine && !_ctx.guestHidden)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 10,
                      class: "row items-center q-gutter-xs"
                    }, [
                      _createVNode(_component_q_btn, {
                        flat: "",
                        dense: "",
                        label: _ctx.t('Fit'),
                        onClick: _ctx.fit
                      }, null, 8, ["label", "onClick"]),
                      _createVNode(_component_q_btn, {
                        flat: "",
                        dense: "",
                        label: "100%",
                        onClick: _ctx.actual
                      }, null, 8, ["onClick"]),
                      _createVNode(_component_q_btn, {
                        flat: "",
                        dense: "",
                        icon: "sym_o_fullscreen",
                        "aria-label": _ctx.t('Full screen stage'),
                        onClick: _ctx.fullscreen
                      }, null, 8, ["aria-label", "onClick"])
                    ]))
                  : _createCommentVNode("", true),
                (_ctx.tabControls)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 11,
                      class: "row items-center q-gutter-xs"
                    }, [
                      _createVNode(_component_q_btn, {
                        flat: "",
                        dense: "",
                        label: _ctx.forward?_ctx.t('Stop scrolling tab'):_ctx.t('Scroll captured tab'),
                        onClick: $event => (_ctx.control('forwardWheel'))
                      }, null, 8, ["label", "onClick"]),
                      _createVNode(_component_q_btn, {
                        flat: "",
                        dense: "",
                        icon: "sym_o_zoom_in",
                        "aria-label": _ctx.t('Zoom in captured tab'),
                        onClick: $event => (_ctx.control('increaseZoomLevel'))
                      }, null, 8, ["aria-label", "onClick"]),
                      _createVNode(_component_q_btn, {
                        flat: "",
                        dense: "",
                        icon: "sym_o_zoom_out",
                        "aria-label": _ctx.t('Zoom out captured tab'),
                        onClick: $event => (_ctx.control('decreaseZoomLevel'))
                      }, null, 8, ["aria-label", "onClick"])
                    ]))
                  : _createCommentVNode("", true),
                (_ctx.notice)
                  ? (_openBlock(), _createElementBlock("div", {
                      key: 12,
                      role: "status",
                      class: "text-caption"
                    }, _toDisplayString(_ctx.notice), 1))
                  : _createCommentVNode("", true)
              ]))
            }
        } },
        "m-call-presenter": { hash: "34340854", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createElementVNode: _createElementVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, createVNode: _createVNode, createTextVNode: _createTextVNode, openBlock: _openBlock, createElementBlock: _createElementBlock, createCommentVNode: _createCommentVNode, resolveDirective: _resolveDirective, withDirectives: _withDirectives, createBlock: _createBlock, Fragment: _Fragment, withModifiers: _withModifiers, renderList: _renderList } = Vue

            return function render(_ctx, _cache) {
              const _component_q_card_section = _resolveComponent("q-card-section")
              const _component_q_item_section = _resolveComponent("q-item-section")
              const _component_q_item = _resolveComponent("q-item")
              const _component_q_select = _resolveComponent("q-select")
              const _component_q_input = _resolveComponent("q-input")
              const _component_q_toggle = _resolveComponent("q-toggle")
              const _component_q_btn = _resolveComponent("q-btn")
              const _component_q_card_actions = _resolveComponent("q-card-actions")
              const _component_q_card = _resolveComponent("q-card")
              const _component_q_dialog = _resolveComponent("q-dialog")
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_chip = _resolveComponent("q-chip")
              const _component_q_space = _resolveComponent("q-space")
              const _component_q_item_label = _resolveComponent("q-item-label")
              const _component_q_list = _resolveComponent("q-list")
              const _component_q_expansion_item = _resolveComponent("q-expansion-item")
              const _directive_close_popup = _resolveDirective("close-popup")

              return (_openBlock(), _createElementBlock("div", { class: "m-call-presenter-host" }, [
                _createVNode(_component_q_dialog, {
                  modelValue: _ctx.call.presenterDialog,
                  "onUpdate:modelValue": $event => ((_ctx.call.presenterDialog) = $event)
                }, {
                  default: _withCtx(() => [
                    _createVNode(_component_q_card, {
                      style: {"width":"min(30rem,95vw)"},
                      class: "m-call-presenter-start"
                    }, {
                      default: _withCtx(() => [
                        _createVNode(_component_q_card_section, null, {
                          default: _withCtx(() => [
                            _createElementVNode("h2", { class: "text-h6 q-my-none" }, _toDisplayString(_ctx.t('Add Assist presenter')), 1),
                            _createElementVNode("p", { class: "text-caption" }, _toDisplayString(_ctx.t('Assist shows a browser on the stage, signed in to an account that only reads, and works it on the requests of the hosts and the people they name.')), 1)
                          ]),
                          _: 1
                        }),
                        _createVNode(_component_q_card_section, { class: "q-gutter-sm" }, {
                          default: _withCtx(() => [
                            _createVNode(_component_q_select, {
                              dense: "",
                              outlined: "",
                              "emit-value": "",
                              "map-options": "",
                              modelValue: _ctx.agentId,
                              "onUpdate:modelValue": $event => ((_ctx.agentId) = $event),
                              options: _ctx.profiles,
                              label: _ctx.t('Presenter profile')
                            }, {
                              "no-option": _withCtx(() => [
                                _createVNode(_component_q_item, null, {
                                  default: _withCtx(() => [
                                    _createVNode(_component_q_item_section, { class: "text-grey" }, {
                                      default: _withCtx(() => [
                                        _createTextVNode(_toDisplayString(_ctx.t('No presenter profile you may use')), 1)
                                      ]),
                                      _: 1
                                    })
                                  ]),
                                  _: 1
                                })
                              ]),
                              _: 1
                            }, 8, ["modelValue", "onUpdate:modelValue", "options", "label"]),
                            _createVNode(_component_q_select, {
                              dense: "",
                              outlined: "",
                              "emit-value": "",
                              "map-options": "",
                              modelValue: _ctx.size,
                              "onUpdate:modelValue": $event => ((_ctx.size) = $event),
                              options: _ctx.sizeOptions,
                              label: _ctx.t('Size')
                            }, null, 8, ["modelValue", "onUpdate:modelValue", "options", "label"]),
                            (_ctx.size === 'custom')
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 0,
                                  class: "row q-gutter-sm items-center"
                                }, [
                                  _createVNode(_component_q_input, {
                                    dense: "",
                                    outlined: "",
                                    type: "number",
                                    class: "col",
                                    modelValue: _ctx.custom.width,
                                    "onUpdate:modelValue": $event => ((_ctx.custom.width) = $event),
                                    modelModifiers: { number: true },
                                    label: _ctx.t('Width')
                                  }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                                  _createVNode(_component_q_input, {
                                    dense: "",
                                    outlined: "",
                                    type: "number",
                                    class: "col",
                                    modelValue: _ctx.custom.height,
                                    "onUpdate:modelValue": $event => ((_ctx.custom.height) = $event),
                                    modelModifiers: { number: true },
                                    label: _ctx.t('Height')
                                  }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                                  _createVNode(_component_q_toggle, {
                                    modelValue: _ctx.custom.scale2,
                                    "onUpdate:modelValue": $event => ((_ctx.custom.scale2) = $event),
                                    label: _ctx.t('Scale 2')
                                  }, null, 8, ["modelValue", "onUpdate:modelValue", "label"])
                                ]))
                              : _createCommentVNode("", true),
                            _createVNode(_component_q_toggle, {
                              modelValue: _ctx.guestsView,
                              "onUpdate:modelValue": $event => ((_ctx.guestsView) = $event),
                              label: _ctx.t('Guests may watch')
                            }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                            _createVNode(_component_q_toggle, {
                              modelValue: _ctx.agentMayResize,
                              "onUpdate:modelValue": $event => ((_ctx.agentMayResize) = $event),
                              label: _ctx.t('Let the presenter change its size')
                            }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                            _createVNode(_component_q_toggle, {
                              "model-value": false,
                              disable: "",
                              label: _ctx.t('External sites (not available yet)')
                            }, null, 8, ["label"]),
                            (_ctx.refusal)
                              ? (_openBlock(), _createElementBlock("div", {
                                  key: 1,
                                  role: "alert",
                                  class: "text-negative text-caption"
                                }, _toDisplayString(_ctx.refusal), 1))
                              : _createCommentVNode("", true)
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
                            ]),
                            _createVNode(_component_q_btn, {
                              unelevated: "",
                              "no-caps": "",
                              color: "primary",
                              disable: !_ctx.agentId || _ctx.busy,
                              loading: _ctx.busy,
                              label: _ctx.t('Start'),
                              onClick: _ctx.start
                            }, null, 8, ["disable", "loading", "label", "onClick"])
                          ]),
                          _: 1
                        })
                      ]),
                      _: 1
                    })
                  ]),
                  _: 1
                }, 8, ["modelValue", "onUpdate:modelValue"]),
                (_ctx.panel)
                  ? (_openBlock(), _createBlock(_component_q_card, {
                      key: 0,
                      flat: "",
                      bordered: "",
                      class: "m-call-presenter-panel q-pa-sm q-mb-sm"
                    }, {
                      default: _withCtx(() => [
                        _createElementVNode("div", { class: "row items-center q-gutter-xs" }, [
                          _createVNode(_component_q_icon, { name: "sym_o_smart_toy" }),
                          _createElementVNode("span", { class: "text-subtitle2" }, _toDisplayString(_ctx.p.agentName || _ctx.t('Assist presenter')), 1),
                          (_ctx.p.account)
                            ? (_openBlock(), _createElementBlock("span", {
                                key: 0,
                                class: "text-caption m-muted"
                              }, "· " + _toDisplayString(_ctx.t('signed in as {account}').replace('{account}', _ctx.p.account)), 1))
                            : _createCommentVNode("", true),
                          _createElementVNode("span", { class: "text-caption m-muted" }, "· " + _toDisplayString(_ctx.p.size) + " · " + _toDisplayString(_ctx.p.externalWeb ? _ctx.t('external sites on') : _ctx.t('internal only')) + _toDisplayString(_ctx.p.guestsView ? ' · ' + _ctx.t('guests may watch') : ''), 1),
                          (_ctx.paused)
                            ? (_openBlock(), _createBlock(_component_q_chip, {
                                key: 1,
                                dense: "",
                                square: "",
                                color: "warning",
                                "text-color": "black"
                              }, {
                                default: _withCtx(() => [
                                  _createTextVNode(_toDisplayString(_ctx.pauseText), 1)
                                ]),
                                _: 1
                              }))
                            : _createCommentVNode("", true),
                          _createVNode(_component_q_space),
                          (!_ctx.paused)
                            ? (_openBlock(), _createBlock(_component_q_btn, {
                                key: 2,
                                flat: "",
                                dense: "",
                                "no-caps": "",
                                icon: "sym_o_pause",
                                label: _ctx.t('Pause'),
                                onClick: $event => (_ctx.act('pausePresenter'))
                              }, null, 8, ["label", "onClick"]))
                            : _createCommentVNode("", true),
                          (_ctx.paused && _ctx.host)
                            ? (_openBlock(), _createBlock(_component_q_btn, {
                                key: 3,
                                flat: "",
                                dense: "",
                                "no-caps": "",
                                icon: "sym_o_play_arrow",
                                color: _ctx.stageBack ? 'primary' : undefined,
                                label: _ctx.stageBack ? _ctx.t('Present again') : _ctx.t('Resume'),
                                onClick: $event => (_ctx.act('resumePresenter'))
                              }, null, 8, ["color", "label", "onClick"]))
                            : _createCommentVNode("", true),
                          (_ctx.canRaise)
                            ? (_openBlock(), _createBlock(_component_q_btn, {
                                key: 4,
                                flat: "",
                                dense: "",
                                "no-caps": "",
                                icon: "sym_o_trending_up",
                                label: _ctx.t('Raise the limit'),
                                onClick: $event => (_ctx.act('raisePresenterCap'))
                              }, null, 8, ["label", "onClick"]))
                            : _createCommentVNode("", true),
                          (_ctx.host && _ctx.onStage)
                            ? (_openBlock(), _createBlock(_component_q_btn, {
                                key: 5,
                                flat: "",
                                dense: "",
                                "no-caps": "",
                                icon: "sym_o_cancel_presentation",
                                label: _ctx.t('Stop presentation'),
                                onClick: _ctx.stopPresentation
                              }, null, 8, ["label", "onClick"]))
                            : _createCommentVNode("", true),
                          (_ctx.host)
                            ? (_openBlock(), _createBlock(_component_q_btn, {
                                key: 6,
                                flat: "",
                                dense: "",
                                "no-caps": "",
                                color: "negative",
                                icon: "sym_o_stop_circle",
                                label: _ctx.t('End'),
                                onClick: _ctx.end
                              }, null, 8, ["label", "onClick"]))
                            : _createCommentVNode("", true)
                        ]),
                        (_ctx.host)
                          ? (_openBlock(), _createElementBlock("div", {
                              key: 0,
                              class: "row items-center q-gutter-xs q-mt-xs m-call-presenter-settings"
                            }, [
                              _createVNode(_component_q_select, {
                                dense: "",
                                outlined: "",
                                "emit-value": "",
                                "map-options": "",
                                "model-value": _ctx.panelSize || _ctx.p.size,
                                options: _ctx.sizeOptions,
                                label: _ctx.t('Size'),
                                style: {"min-width":"9rem"},
                                "onUpdate:modelValue": _ctx.changeSize
                              }, null, 8, ["model-value", "options", "label", "onUpdate:modelValue"]),
                              (_ctx.panelSize === 'custom')
                                ? (_openBlock(), _createElementBlock(_Fragment, { key: 0 }, [
                                    _createVNode(_component_q_input, {
                                      dense: "",
                                      outlined: "",
                                      type: "number",
                                      style: {"width":"6rem"},
                                      modelValue: _ctx.custom.width,
                                      "onUpdate:modelValue": $event => ((_ctx.custom.width) = $event),
                                      modelModifiers: { number: true },
                                      label: _ctx.t('Width')
                                    }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                                    _createVNode(_component_q_input, {
                                      dense: "",
                                      outlined: "",
                                      type: "number",
                                      style: {"width":"6rem"},
                                      modelValue: _ctx.custom.height,
                                      "onUpdate:modelValue": $event => ((_ctx.custom.height) = $event),
                                      modelModifiers: { number: true },
                                      label: _ctx.t('Height')
                                    }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                                    _createVNode(_component_q_toggle, {
                                      modelValue: _ctx.custom.scale2,
                                      "onUpdate:modelValue": $event => ((_ctx.custom.scale2) = $event),
                                      label: _ctx.t('Scale 2')
                                    }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                                    _createVNode(_component_q_btn, {
                                      flat: "",
                                      dense: "",
                                      "no-caps": "",
                                      label: _ctx.t('Apply'),
                                      onClick: _ctx.applyCustomSize
                                    }, null, 8, ["label", "onClick"])
                                  ], 64))
                                : _createCommentVNode("", true),
                              _createVNode(_component_q_toggle, {
                                "model-value": !!_ctx.p.guestsView,
                                label: _ctx.t('Guests may watch'),
                                "onUpdate:modelValue": (v) => _ctx.setToggle('guestsView', v)
                              }, null, 8, ["model-value", "label", "onUpdate:modelValue"]),
                              _createVNode(_component_q_toggle, {
                                "model-value": !!_ctx.p.agentMayResize,
                                label: _ctx.t('Let the presenter change its size'),
                                "onUpdate:modelValue": (v) => _ctx.setToggle('agentMayResize', v)
                              }, null, 8, ["model-value", "label", "onUpdate:modelValue"])
                            ]))
                          : _createCommentVNode("", true),
                        _createElementVNode("form", {
                          class: "row q-gutter-xs q-mt-xs",
                          onSubmit: _withModifiers(_ctx.sendRequest, ["prevent"])
                        }, [
                          _createVNode(_component_q_input, {
                            dense: "",
                            outlined: "",
                            class: "col",
                            modelValue: _ctx.requestText,
                            "onUpdate:modelValue": $event => ((_ctx.requestText) = $event),
                            label: _ctx.t('Ask Assist to…')
                          }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                          _createVNode(_component_q_btn, {
                            unelevated: "",
                            "no-caps": "",
                            color: "primary",
                            type: "submit",
                            disable: !_ctx.requestText.trim(),
                            label: _ctx.t('Send')
                          }, null, 8, ["disable", "label"])
                        ], 40, ["onSubmit"]),
                        (_ctx.queue.length)
                          ? (_openBlock(), _createBlock(_component_q_list, {
                              key: 1,
                              dense: "",
                              class: "q-mt-xs"
                            }, {
                              default: _withCtx(() => [
                                _createVNode(_component_q_item_label, { header: "" }, {
                                  default: _withCtx(() => [
                                    _createTextVNode(_toDisplayString(_ctx.t('Requests')), 1)
                                  ]),
                                  _: 1
                                }),
                                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.queue, (r) => {
                                  return (_openBlock(), _createBlock(_component_q_item, {
                                    key: r.presenterRequestId
                                  }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_item_section, null, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_item_label, null, {
                                            default: _withCtx(() => [
                                              _createTextVNode(_toDisplayString(r.text), 1)
                                            ]),
                                            _: 2
                                          }, 1024),
                                          _createVNode(_component_q_item_label, { caption: "" }, {
                                            default: _withCtx(() => [
                                              _createTextVNode(_toDisplayString(r.requestedByName || r.requestedBy) + " · " + _toDisplayString(r.status === 'running' ? _ctx.t('running') : _ctx.t('waiting')), 1)
                                            ]),
                                            _: 2
                                          }, 1024)
                                        ]),
                                        _: 2
                                      }, 1024),
                                      (_ctx.host)
                                        ? (_openBlock(), _createBlock(_component_q_item_section, {
                                            key: 0,
                                            side: ""
                                          }, {
                                            default: _withCtx(() => [
                                              _createVNode(_component_q_btn, {
                                                flat: "",
                                                dense: "",
                                                "no-caps": "",
                                                label: r.status === 'running' ? _ctx.t('Cancel') : _ctx.t('Drop'),
                                                onClick: $event => (_ctx.act(r.status === 'running' ? 'cancelPresenterRequest' : 'dropPresenterRequest', {presenterRequestId: r.presenterRequestId}))
                                              }, null, 8, ["label", "onClick"])
                                            ]),
                                            _: 2
                                          }, 1024))
                                        : _createCommentVNode("", true)
                                    ]),
                                    _: 2
                                  }, 1024))
                                }), 128))
                              ]),
                              _: 1
                            }))
                          : _createCommentVNode("", true),
                        (_ctx.host && _ctx.asks.length)
                          ? (_openBlock(), _createBlock(_component_q_list, {
                              key: 2,
                              dense: "",
                              class: "q-mt-xs"
                            }, {
                              default: _withCtx(() => [
                                _createVNode(_component_q_item_label, { header: "" }, {
                                  default: _withCtx(() => [
                                    _createTextVNode(_toDisplayString(_ctx.t('Asks')), 1)
                                  ]),
                                  _: 1
                                }),
                                (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.asks, (r) => {
                                  return (_openBlock(), _createBlock(_component_q_item, {
                                    key: r.presenterRequestId
                                  }, {
                                    default: _withCtx(() => [
                                      _createVNode(_component_q_item_section, null, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_item_label, null, {
                                            default: _withCtx(() => [
                                              _createTextVNode(_toDisplayString(r.text), 1)
                                            ]),
                                            _: 2
                                          }, 1024),
                                          _createVNode(_component_q_item_label, { caption: "" }, {
                                            default: _withCtx(() => [
                                              _createTextVNode(_toDisplayString(r.requestedByName || r.requestedBy), 1)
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
                                          _createVNode(_component_q_btn, {
                                            flat: "",
                                            dense: "",
                                            "no-caps": "",
                                            label: _ctx.t('Approve once'),
                                            onClick: $event => (_ctx.act('decidePresenterAsk', {presenterRequestId: r.presenterRequestId, decision: 'once'}))
                                          }, null, 8, ["label", "onClick"]),
                                          _createVNode(_component_q_btn, {
                                            flat: "",
                                            dense: "",
                                            "no-caps": "",
                                            label: _ctx.t('Approve and make director'),
                                            onClick: $event => (_ctx.act('decidePresenterAsk', {presenterRequestId: r.presenterRequestId, decision: 'director'}))
                                          }, null, 8, ["label", "onClick"]),
                                          _createVNode(_component_q_btn, {
                                            flat: "",
                                            dense: "",
                                            "no-caps": "",
                                            color: "negative",
                                            label: _ctx.t('Decline'),
                                            onClick: $event => (_ctx.act('decidePresenterAsk', {presenterRequestId: r.presenterRequestId, decision: 'decline'}))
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
                            }))
                          : _createCommentVNode("", true),
                        (_ctx.host)
                          ? (_openBlock(), _createElementBlock("div", {
                              key: 3,
                              class: "row items-center q-gutter-xs q-mt-xs"
                            }, [
                              _createElementVNode("span", { class: "text-caption" }, _toDisplayString(_ctx.t('Directors')) + ":", 1),
                              (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.directors, (userId) => {
                                return (_openBlock(), _createBlock(_component_q_chip, {
                                  key: userId,
                                  dense: "",
                                  removable: "",
                                  onRemove: $event => (_ctx.act('revokePresenterDirector', {userId}))
                                }, {
                                  default: _withCtx(() => [
                                    _createTextVNode(_toDisplayString(_ctx.nameOf(userId)), 1)
                                  ]),
                                  _: 2
                                }, 1032, ["onRemove"]))
                              }), 128)),
                              (_ctx.candidates.length)
                                ? (_openBlock(), _createBlock(_component_q_select, {
                                    key: 0,
                                    dense: "",
                                    outlined: "",
                                    "emit-value": "",
                                    "map-options": "",
                                    modelValue: _ctx.directorId,
                                    "onUpdate:modelValue": $event => ((_ctx.directorId) = $event),
                                    options: _ctx.candidates,
                                    label: _ctx.t('Name a director'),
                                    style: {"min-width":"12rem"}
                                  }, null, 8, ["modelValue", "onUpdate:modelValue", "options", "label"]))
                                : _createCommentVNode("", true),
                              (_ctx.directorId)
                                ? (_openBlock(), _createBlock(_component_q_btn, {
                                    key: 1,
                                    flat: "",
                                    dense: "",
                                    "no-caps": "",
                                    label: _ctx.t('Add'),
                                    onClick: _ctx.grant
                                  }, null, 8, ["label", "onClick"]))
                                : _createCommentVNode("", true)
                            ]))
                          : _createCommentVNode("", true),
                        (_ctx.acts.length)
                          ? (_openBlock(), _createBlock(_component_q_expansion_item, {
                              key: 4,
                              dense: "",
                              label: _ctx.t('What it did'),
                              class: "q-mt-xs"
                            }, {
                              default: _withCtx(() => [
                                _createVNode(_component_q_list, { dense: "" }, {
                                  default: _withCtx(() => [
                                    (_openBlock(true), _createElementBlock(_Fragment, null, _renderList(_ctx.acts, (a, i) => {
                                      return (_openBlock(), _createBlock(_component_q_item, { key: i }, {
                                        default: _withCtx(() => [
                                          _createVNode(_component_q_item_section, null, {
                                            default: _withCtx(() => [
                                              _createVNode(_component_q_item_label, { class: "text-caption" }, {
                                                default: _withCtx(() => [
                                                  _createTextVNode(_toDisplayString(a.summary || (a.tool + ' ' + (a.action || ''))), 1)
                                                ]),
                                                _: 2
                                              }, 1024),
                                              _createVNode(_component_q_item_label, { caption: "" }, {
                                                default: _withCtx(() => [
                                                  _createTextVNode(_toDisplayString(a.by ? _ctx.nameOf(a.by) + ' · ' : '') + _toDisplayString(a.url), 1)
                                                ]),
                                                _: 2
                                              }, 1024)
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
                            }, 8, ["label"]))
                          : _createCommentVNode("", true),
                        (_ctx.refusal)
                          ? (_openBlock(), _createElementBlock("div", {
                              key: 5,
                              role: "alert",
                              class: "text-negative text-caption"
                            }, _toDisplayString(_ctx.refusal), 1))
                          : _createCommentVNode("", true)
                      ]),
                      _: 1
                    }))
                  : _createCommentVNode("", true),
                (_ctx.canAsk)
                  ? (_openBlock(), _createElementBlock("form", {
                      key: 1,
                      class: "m-call-presenter-ask row q-gutter-xs q-mb-sm",
                      onSubmit: _withModifiers(_ctx.sendAsk, ["prevent"])
                    }, [
                      _createVNode(_component_q_input, {
                        dense: "",
                        outlined: "",
                        class: "col",
                        modelValue: _ctx.askText,
                        "onUpdate:modelValue": $event => ((_ctx.askText) = $event),
                        label: _ctx.t('Ask the presenter')
                      }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]),
                      _createVNode(_component_q_btn, {
                        flat: "",
                        "no-caps": "",
                        type: "submit",
                        disable: !_ctx.askText.trim(),
                        label: _ctx.t('Ask')
                      }, null, 8, ["disable", "label"])
                    ], 40, ["onSubmit"]))
                  : _createCommentVNode("", true)
              ]))
            }
        } },
        "m-call-video": { hash: "f8b0eee5", make: function (Vue) {
            const { normalizeStyle: _normalizeStyle, openBlock: _openBlock, createElementBlock: _createElementBlock } = Vue

            return function render(_ctx, _cache) {
              return (_openBlock(), _createElementBlock("video", {
                ref: "video",
                autoplay: "",
                playsinline: "",
                muted: _ctx.muted,
                class: "m-call-video",
                style: _normalizeStyle(_ctx.mirror ? 'transform:scaleX(-1)' : '')
              }, null, 12, ["muted"]))
            }
        } },
        "m-transcript-save": { hash: "c9561951", make: function (Vue) {
            const { toDisplayString: _toDisplayString, createTextVNode: _createTextVNode, resolveComponent: _resolveComponent, withCtx: _withCtx, createVNode: _createVNode, openBlock: _openBlock, createBlock: _createBlock, createCommentVNode: _createCommentVNode, createElementBlock: _createElementBlock, createElementVNode: _createElementVNode, resolveDirective: _resolveDirective, withDirectives: _withDirectives } = Vue

            return function render(_ctx, _cache) {
              const _component_q_card_section = _resolveComponent("q-card-section")
              const _component_q_spinner = _resolveComponent("q-spinner")
              const _component_q_option_group = _resolveComponent("q-option-group")
              const _component_q_input = _resolveComponent("q-input")
              const _component_q_checkbox = _resolveComponent("q-checkbox")
              const _component_q_icon = _resolveComponent("q-icon")
              const _component_q_banner = _resolveComponent("q-banner")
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
                  _createVNode(_component_q_card, {
                    class: "m-transcript-save",
                    style: {"min-width":"min(480px,92vw)"}
                  }, {
                    default: _withCtx(() => [
                      _createVNode(_component_q_card_section, { class: "text-h6" }, {
                        default: _withCtx(() => [
                          _createTextVNode(_toDisplayString(_ctx.t('Save the transcript')), 1)
                        ]),
                        _: 1
                      }),
                      (_ctx.error)
                        ? (_openBlock(), _createBlock(_component_q_card_section, {
                            key: 0,
                            class: "text-negative"
                          }, {
                            default: _withCtx(() => [
                              _createTextVNode(_toDisplayString(_ctx.error), 1)
                            ]),
                            _: 1
                          }))
                        : (!_ctx.options)
                          ? (_openBlock(), _createBlock(_component_q_card_section, {
                              key: 1,
                              class: "row justify-center"
                            }, {
                              default: _withCtx(() => [
                                _createVNode(_component_q_spinner, { size: "24px" })
                              ]),
                              _: 1
                            }))
                          : (_openBlock(), _createBlock(_component_q_card_section, {
                              key: 2,
                              class: "column q-gutter-sm"
                            }, {
                              default: _withCtx(() => [
                                (_ctx.options.turnCount === 0)
                                  ? (_openBlock(), _createElementBlock("div", {
                                      key: 0,
                                      class: "text-caption text-warning"
                                    }, _toDisplayString(_ctx.t('Nothing has been transcribed yet: the document has only the call\'s details.')), 1))
                                  : _createCommentVNode("", true),
                                _createVNode(_component_q_option_group, {
                                  modelValue: _ctx.target,
                                  "onUpdate:modelValue": $event => ((_ctx.target) = $event),
                                  options: _ctx.targets,
                                  class: "m-transcript-target"
                                }, null, 8, ["modelValue", "onUpdate:modelValue", "options"]),
                                (_ctx.target === 'knowledge')
                                  ? (_openBlock(), _createBlock(_component_q_input, {
                                      key: 1,
                                      modelValue: _ctx.pageName,
                                      "onUpdate:modelValue": $event => ((_ctx.pageName) = $event),
                                      outlined: "",
                                      dense: "",
                                      label: _ctx.t('Page name')
                                    }, null, 8, ["modelValue", "onUpdate:modelValue", "label"]))
                                  : (_openBlock(), _createBlock(_component_q_input, {
                                      key: 2,
                                      modelValue: _ctx.filePath,
                                      "onUpdate:modelValue": $event => ((_ctx.filePath) = $event),
                                      outlined: "",
                                      dense: "",
                                      label: _ctx.t('File')
                                    }, null, 8, ["modelValue", "onUpdate:modelValue", "label"])),
                                _createVNode(_component_q_checkbox, {
                                  modelValue: _ctx.summary,
                                  "onUpdate:modelValue": $event => ((_ctx.summary) = $event),
                                  disable: !_ctx.summaryInfo.available,
                                  class: "m-transcript-summary",
                                  label: _ctx.t('Add a summary, decisions and action items by Assist')
                                }, null, 8, ["modelValue", "onUpdate:modelValue", "disable", "label"]),
                                (!_ctx.summaryInfo.available)
                                  ? (_openBlock(), _createElementBlock("div", {
                                      key: 3,
                                      class: "text-caption m-muted"
                                    }, _toDisplayString(_ctx.t('No model is set up to summarize.')), 1))
                                  : _createCommentVNode("", true),
                                (_ctx.summaryAway)
                                  ? (_openBlock(), _createBlock(_component_q_banner, {
                                      key: 4,
                                      dense: "",
                                      rounded: "",
                                      class: "m-tonal text-warning m-transcript-away"
                                    }, {
                                      avatar: _withCtx(() => [
                                        _createVNode(_component_q_icon, { name: "sym_o_cloud_upload" })
                                      ]),
                                      default: _withCtx(() => [
                                        _createTextVNode(_toDisplayString(_ctx.t('To be summarized, the transcript is sent to {provider}, outside this server.').replace('{provider}', _ctx.summaryInfo.providerLabel || _ctx.t('a model'))), 1)
                                      ]),
                                      _: 1
                                    }))
                                  : _createCommentVNode("", true),
                                _createElementVNode("div", { class: "text-caption m-muted" }, _toDisplayString(_ctx.t('Only you can see it until you share it from the space or the file.')), 1),
                                (_ctx.options.outlivesSource)
                                  ? (_openBlock(), _createElementBlock("div", {
                                      key: 5,
                                      class: "text-caption m-muted m-transcript-outlives"
                                    }, _toDisplayString(_ctx.options.kind === 'recording' ? _ctx.t('The saved copy is yours: it stays when the recording is deleted.') : _ctx.t('The saved copy is yours: it stays when the call\'s transcript expires.')), 1))
                                  : _createCommentVNode("", true)
                              ]),
                              _: 1
                            })),
                      _createVNode(_component_q_card_actions, { align: "right" }, {
                        default: _withCtx(() => [
                          _withDirectives(_createVNode(_component_q_btn, {
                            flat: "",
                            "no-caps": "",
                            label: _ctx.t('Cancel')
                          }, null, 8, ["label"]), [
                            [_directive_close_popup]
                          ]),
                          _createVNode(_component_q_btn, {
                            unelevated: "",
                            "no-caps": "",
                            color: "primary",
                            label: _ctx.t('Save'),
                            loading: _ctx.busy,
                            disable: !_ctx.options || !!_ctx.error,
                            onClick: _ctx.save
                          }, null, 8, ["label", "loading", "disable", "onClick"])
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
        } }
    });
})(globalThis.moqui);
