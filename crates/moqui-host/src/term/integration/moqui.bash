# MR Moqui terminal shell integration for bash (plans/archive/Terminal-Fancy.md §11.2), read through ENV by a bash
# started in POSIX mode: it leaves POSIX mode, reads the user's own startup files as the shell would have, then writes
# OSC 133 around each prompt and command and OSC 7 with the directory, so the terminal knows where prompts are, when a
# command runs and how it ended. Before bash 4.4 a DEBUG trap of the user's own is replaced.
builtin set +o posix
builtin unset ENV
if [ -n "${MOQUI_SHELL_LOGIN-}" ]; then
    builtin unset MOQUI_SHELL_LOGIN
    [ -r /etc/profile ] && builtin source /etc/profile
    for __moqui_file in ~/.bash_profile ~/.bash_login ~/.profile; do
        if [ -r "$__moqui_file" ]; then builtin source "$__moqui_file"; break; fi
    done
    builtin unset __moqui_file
elif [ -r ~/.bashrc ]; then
    builtin source ~/.bashrc
fi

__moqui_ran=
__moqui_nothing=
__moqui_last=
# PS0 (bash 4.4) is written as each command line starts, before a subshell's output too, and its expansion sets
# __moqui_ran; with an older bash, or one whose prompts are not expanded, a DEBUG trap does it, which a line of only a
# subshell runs late.
__moqui_ps0=
if (( BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] >= 404 )) && builtin shopt -q promptvars; then
    __moqui_ps0='${__moqui_nothing:__moqui_ran=1:0}\e]133;C\a'
fi
__moqui_at_prompt=
__moqui_prompt() {
    local status=$?
    if [ -n "$__moqui_ran" ]; then
        builtin printf '\e]133;D;%s\a' "$status"
    elif [ "$status" = 2 ] && [ "$__moqui_last" != 2 ]; then
        # a line that does not parse starts no command, and leaves 2
        builtin printf '\e]133;D;2\a'
    fi
    __moqui_ran=
    __moqui_last=$status
    if [[ -n "$__moqui_ps0" && "${PS0-}" != *__moqui_ran* ]]; then
        # a PS0 of the user's own that marks the start itself keeps its mark
        if [[ "${PS0-}" == *'133;C'* ]]; then PS0="${__moqui_ps0%%\\*}$PS0"; else PS0="$__moqui_ps0${PS0-}"; fi
    fi
    builtin printf '\e]7;file://%s%s\a\e]133;A\a' "${HOSTNAME-}" "${PWD// /%20}"
    return $status
}
__moqui_preexec() {
    [ -n "${COMP_LINE-}" ] && return
    [ -z "$__moqui_at_prompt" ] && return
    __moqui_at_prompt=
    __moqui_ran=1
    builtin printf '\e]133;C\a'
}
if [[ "$(builtin declare -p PROMPT_COMMAND 2>/dev/null)" == "declare -a"* ]]; then
    PROMPT_COMMAND=(__moqui_prompt "${PROMPT_COMMAND[@]}" "__moqui_at_prompt=1")
else
    PROMPT_COMMAND="__moqui_prompt${PROMPT_COMMAND:+;$PROMPT_COMMAND};__moqui_at_prompt=1"
fi
[[ "$PS1" == *'133;B'* ]] || PS1="$PS1"'\[\e]133;B\a\]'
[[ -n "$__moqui_ps0" ]] || builtin trap '__moqui_preexec' DEBUG
