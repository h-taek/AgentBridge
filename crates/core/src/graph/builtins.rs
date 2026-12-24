//! 언어에 원래 있는 함수·메서드 이름. 앞에 붙은 것이 무엇인지 끝내 모를 때 이 이름이면 잇지 않는다(spec/02 4.16절).

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

const TABLE: &[(&str, &str)] = &[
    (
        "js",
        "require fetch setTimeout setInterval clearTimeout clearInterval queueMicrotask structuredClone parseInt parseFloat isNaN isFinite \
         encodeURIComponent decodeURIComponent encodeURI decodeURI alert confirm prompt requestAnimationFrame cancelAnimationFrame \
         String Number Boolean Array Object Symbol BigInt Map Set WeakMap WeakSet Date Error TypeError RangeError RegExp Promise Proxy URL \
         push pop shift unshift slice splice concat join reverse sort indexOf lastIndexOf includes find findIndex findLast findLastIndex filter \
         map forEach reduce reduceRight some every flat flatMap fill keys values entries at with toSorted toReversed toSpliced copyWithin from of isArray \
         charAt charCodeAt codePointAt split replace replaceAll trim trimStart trimEnd padStart padEnd startsWith endsWith substring substr match \
         matchAll search repeat toLowerCase toUpperCase toString toFixed toLocaleString normalize localeCompare get set has delete add clear size \
         then catch finally all race any allSettled resolve reject call apply bind test exec assign freeze fromEntries getPrototypeOf \
         defineProperty hasOwnProperty hasOwn stringify parse log warn error info debug getTime toISOString now abs floor ceil round max min \
         random sqrt pow next return throw write end on once off emit addEventListener removeEventListener dispatchEvent preventDefault \
         stopPropagation querySelector querySelectorAll getElementById getAttribute setAttribute removeAttribute appendChild append remove \
         createElement focus blur click closest contains getBoundingClientRect scrollTo scrollIntoView json text blob arrayBuffer abort \
         describe it expect suite before after beforeEach afterEach beforeAll afterAll setup teardown Event CustomEvent MouseEvent \
         KeyboardEvent PointerEvent WheelEvent InputEvent MessageEvent DragEvent ResizeObserver MutationObserver IntersectionObserver \
         AbortController FormData Blob File FileReader Headers Request Response Image Audio Worker WebSocket TextEncoder TextDecoder \
         URLSearchParams Uint8Array Uint16Array Uint32Array Int32Array Float32Array Float64Array ArrayBuffer DataView DOMRect DOMParser",
    ),
    (
        "python",
        "abs all any ascii bin bool breakpoint bytearray bytes callable chr classmethod compile complex delattr dict dir divmod enumerate eval \
         exec filter float format frozenset getattr globals hasattr hash help hex id input int isinstance issubclass iter len list locals map \
         max memoryview min next object oct open ord pow print property range repr reversed round set setattr slice sorted staticmethod str \
         sum super tuple type vars zip append extend insert remove pop clear index count sort reverse copy get items keys values update \
         setdefault popitem fromkeys add discard union intersection difference symmetric_difference issubset issuperset capitalize casefold \
         center encode decode endswith startswith expandtabs find rfind isalnum isalpha isdigit islower isspace isupper join ljust lower lstrip \
         partition replace rindex rjust rpartition rsplit rstrip split splitlines strip swapcase title translate upper zfill read readline \
         readlines write writelines close flush seek tell truncate fileno exists is_file is_dir mkdir glob rglob iterdir unlink rename resolve \
         read_text write_text read_bytes write_bytes group groups groupdict match search findall finditer sub fullmatch strftime isoformat \
         timestamp send throw result done cancel acquire release start run wait put submit",
    ),
    (
        "rust",
        "Some None Ok Err Box Vec String println eprintln print eprint format write writeln panic assert assert_eq assert_ne debug_assert \
         debug_assert_eq vec matches todo unimplemented unreachable include_str include_bytes concat env option_env cfg dbg json drop \
         len is_empty push push_str pop insert remove clear get get_mut contains contains_key entry or_insert or_insert_with or_default \
         or_insert_with_key extend append drain retain truncate resize split_off swap swap_remove first last first_mut last_mut iter iter_mut \
         into_iter keys values values_mut map map_err map_or map_or_else and_then or_else or and xor filter filter_map flat_map flatten fold \
         reduce sum product count min max min_by min_by_key max_by max_by_key any all find find_map position rposition rev zip chain cycle \
         enumerate peekable skip skip_while take take_while step_by scan inspect fuse partition collect cloned copied next next_back nth peek \
         next_if by_ref windows chunks chunks_exact sort sort_by sort_by_key sort_unstable dedup dedup_by_key binary_search reverse concat join \
         to_vec as_slice as_mut_slice copy_from_slice extend_from_slice starts_with ends_with strip_prefix strip_suffix split splitn rsplit \
         rsplitn split_once rsplit_once split_at split_whitespace split_terminator lines chars char_indices bytes trim trim_start trim_end \
         trim_matches trim_start_matches trim_end_matches replace replacen to_lowercase to_uppercase to_ascii_lowercase to_ascii_uppercase \
         repeat parse as_str as_bytes as_ref as_mut as_deref as_ptr to_string to_owned into from try_into try_from into_bytes into_boxed_str \
         rfind find_iter is_some is_none is_ok is_err is_some_and is_none_or is_ok_and unwrap unwrap_or unwrap_or_else unwrap_or_default \
         expect expect_err ok err ok_or ok_or_else take replace get_or_insert_with then then_some clone clone_from eq ne cmp partial_cmp lt le \
         gt ge hash fmt default borrow borrow_mut lock try_lock read write load store swap fetch_add fetch_sub compare_exchange downgrade \
         upgrade spawn abort join send try_send recv try_recv notify_one notify_waiters notified await poll flush read_to_string read_to_end \
         read_line write_all write_str seek display to_str to_string_lossy to_path_buf as_path parent file_name file_stem extension exists \
         is_file is_dir components with_extension canonicalize metadata args arg env current_dir stdin stdout stderr output status wait kill id \
         elapsed duration_since as_secs as_millis as_secs_f64 checked_add checked_sub saturating_add saturating_sub wrapping_add min_value abs \
         pow sqrt floor ceil round clamp is_alphanumeric is_alphabetic is_ascii_digit is_ascii_alphanumeric is_whitespace is_numeric \
         is_char_boundary len_utf8 as_object as_array as_u64 as_i64 as_f64 as_bool finish field debug_struct source",
    ),
    (
        "go",
        "append cap clear close complex copy delete imag len make max min new panic print println real recover string int int64 float64 byte rune \
         error bool Error String Lock Unlock RLock RUnlock Add Done Wait Do Load Store Swap Delete Range Read Write Close Flush Seek ReadAll \
         Printf Println Print Sprintf Sprint Errorf Fprintf Fprintln Scan Text Bytes Len Cap Reset Next Value Err Unwrap Is As",
    ),
    (
        "jvm",
        "println print printf format require check error listOf mapOf setOf mutableListOf mutableMapOf mutableSetOf arrayOf emptyList emptyMap \
         let run apply also with lazy to until toString equals hashCode getClass notify notifyAll wait clone compareTo add addAll remove \
         removeAll removeIf clear contains containsAll containsKey containsValue get getOrDefault getOrElse getOrNull getOrPut put putAll \
         putIfAbsent computeIfAbsent computeIfPresent merge size isEmpty isNotEmpty isBlank isNotBlank isNullOrEmpty iterator hasNext next \
         keySet values entrySet getKey getValue set indexOf lastIndexOf subList sort sorted sortedBy sortedWith reversed toArray toList \
         toMutableList toSet toMap stream map mapNotNull flatMap filter filterNot filterNotNull forEach forEachIndexed reduce fold foldLeft \
         foldRight collect findFirst find first firstOrNull last lastOrNull single any all none anyMatch allMatch noneMatch count sum sumOf \
         max min maxBy minBy groupBy associate associateBy partition zip flatten distinct take drop limit skip joinToString mkString head tail \
         headOption nonEmpty length charAt substring split trim replace replaceAll startsWith endsWith matches toLowerCase toUpperCase \
         lowercase uppercase concat join valueOf parseInt intValue append insert reverse delete isPresent orElse orElseGet orElseThrow \
         ifPresent ofNullable of toInt toLong toDouble toFloat toByte toShort toChar toUInt toULong getMessage printStackTrace getName close read write flush start submit execute get await launch async",
    ),
    (
        "apple",
        "print debugPrint fatalError precondition preconditionFailure assert assertionFailure min max abs zip stride type String Int Double Float \
         Bool Array Set Dictionary Data Date URL append insert remove removeAll removeFirst removeLast popLast contains firstIndex lastIndex \
         first last map compactMap flatMap filter reduce forEach sorted sort reversed reverse enumerated joined split components \
         trimmingCharacters replacingOccurrences hasPrefix hasSuffix lowercased uppercased prefix suffix dropFirst dropLast allSatisfy \
         index update merge mapValues keys values isEmpty count encode decode resume cancel async sync asyncAfter sink store assign receive \
         description hash init",
    ),
    (
        "c",
        "printf fprintf sprintf snprintf vsnprintf scanf sscanf puts putchar getchar fopen fclose fread fwrite fgets fputs fseek ftell fflush \
         malloc calloc realloc free memcpy memmove memset memcmp strlen strcpy strncpy strcat strncat strcmp strncmp strchr strrchr strstr \
         strtok strdup atoi atof strtol strtoul strtod abs exit abort assert sizeof qsort bsearch rand srand time open close read write move \
         forward swap make_unique make_shared get reset release push_back emplace_back pop_back push_front pop_front push pop top front back \
         begin end cbegin cend rbegin rend size length empty clear insert emplace erase find count at resize reserve capacity data substr \
         append c_str compare replace str sort reverse max min to_string stoi lock unlock join detach load store wait notify_one notify_all \
         alloc init copy retain autorelease dealloc description count objectAtIndex objectForKey setObject addObject removeObject NSLog",
    ),
    (
        "csharp",
        "ToString Equals GetHashCode GetType nameof Add AddRange Remove RemoveAt RemoveAll Clear Contains ContainsKey ContainsValue TryGetValue \
         TryAdd Insert IndexOf Sort Reverse ToArray ToList ToDictionary ToHashSet Select SelectMany Where First FirstOrDefault Last \
         LastOrDefault Single SingleOrDefault Any All Count Sum Max Min Average OrderBy OrderByDescending ThenBy GroupBy Join Distinct Skip \
         Take Zip Aggregate Cast OfType Concat Union Except Intersect ForEach Find FindIndex Exists Split Trim TrimStart TrimEnd Replace \
         StartsWith EndsWith Substring ToLower ToUpper Format IsNullOrEmpty IsNullOrWhiteSpace Append AppendLine Parse TryParse WriteLine \
         Write ReadLine ReadToEnd Read Close Dispose Flush ConfigureAwait GetAwaiter GetResult Wait Run Delay WhenAll WhenAny ContinueWith \
         Invoke BeginInvoke Push Pop Peek Enqueue Dequeue CompareTo",
    ),
    (
        "php",
        "isset empty unset count strlen strpos str_replace substr trim explode implode sprintf printf print_r var_dump array_map array_filter \
         array_merge array_keys array_values array_push array_pop array_shift in_array array_key_exists is_null is_array is_string is_int \
         json_encode json_decode file_get_contents file_put_contents file_exists define defined die exit max min abs round floor ceil date time \
         getMessage getCode getTraceAsString format modify bind execute fetch fetchAll prepare query",
    ),
    (
        "ruby",
        "puts print p pp require require_relative load raise include extend prepend attr_accessor attr_reader attr_writer private public \
         protected module_function lambda proc loop catch throw format sprintf rand sleep gets new class is_a kind_of instance_of respond_to \
         send public_send method tap then freeze dup clone nil to_s to_i to_f to_a to_h to_sym inspect each each_with_index each_with_object \
         each_slice each_cons map flat_map collect select filter reject find detect find_index inject reduce sum count min max min_by max_by \
         sort sort_by group_by partition zip uniq compact flatten reverse rotate first last push pop shift unshift insert delete delete_at \
         delete_if keep_if clear concat include any all none one empty size length keys values key value fetch dig store merge update \
         transform_values transform_keys has_key join split strip chomp chop sub gsub match scan start_with end_with upcase downcase \
         capitalize index slice call open read write close puts nil?",
    ),
    (
        "dart",
        "print identical add addAll remove removeAt removeWhere removeLast clear contains containsKey containsValue putIfAbsent update insert \
         indexOf map where whereType expand forEach fold reduce every any firstWhere lastWhere singleWhere toList toSet toString sort reversed \
         sublist join split trim replaceAll replaceFirst startsWith endsWith substring toLowerCase toUpperCase padLeft padRight compareTo then \
         catchError whenComplete listen cancel complete close elementAt take skip parse tryParse noSuchMethod setState",
    ),
    (
        "lua",
        "assert collectgarbage dofile error getmetatable ipairs load loadfile loadstring next pairs pcall print rawequal rawget rawset require \
         select setmetatable tonumber tostring type unpack xpcall byte char find format gmatch gsub len lower match rep reverse sub upper \
         concat insert remove sort pack open close read write lines seek flush",
    ),
    (
        "r",
        "c list vector matrix data.frame factor length names nrow ncol dim print cat paste paste0 sprintf format lapply sapply vapply mapply \
         apply tapply Map Filter Reduce do.call return stop warning message tryCatch if is.null is.na is.character is.numeric as.character \
         as.numeric as.integer seq seq_len seq_along rep rev sort order unique which any all sum mean median sd var min max abs sqrt round \
         library require requireNamespace loadNamespace source head tail merge rbind cbind unlist setdiff union intersect nchar substr gsub sub \
         grepl strsplit toupper tolower trimws file.path readRDS saveRDS read.csv write.csv plot invisible identical stopifnot",
    ),
    (
        "solidity",
        "require assert revert keccak256 sha256 ripemd160 ecrecover addmod mulmod blockhash gasleft selfdestruct push pop transfer send call \
         delegatecall staticcall encode encodePacked encodeWithSelector encodeWithSignature decode concat wrap unwrap address payable",
    ),
];

static BY_FAMILY: LazyLock<HashMap<&str, HashSet<&str>>> = LazyLock::new(|| {
    TABLE
        .iter()
        .map(|(f, names)| (*f, names.split_whitespace().collect()))
        .collect()
});

pub fn is_builtin(family: &str, name: &str) -> bool {
    BY_FAMILY.get(family).is_some_and(|s| s.contains(name))
}

/// 부른 대상과 같은 타입을 돌려주는 메서드. 우리 타입에 그런 메서드가 따로 없을 때만 쓴다.
pub fn keeps_type(name: &str) -> bool {
    const NAMES: &[&str] = &[
        "clone",
        "default",
        "from",
        "unwrap",
        "expect",
        "unwrap_or_default",
        "unwrap_or_else",
        "unwrap_or",
        "borrow",
        "borrow_mut",
        "lock",
        "read",
        "write",
        "as_ref",
        "as_mut",
        "as_deref",
        "as_deref_mut",
        "to_owned",
        "cloned",
        "copied",
        "take",
        "upgrade",
        "downgrade",
        "ok",
        "ok_or",
        "ok_or_else",
        "map_err",
        "get",
        "load",
        "new",
        "alloc",
        "init",
        "copy",
        "also",
        "apply",
        "dup",
        "freeze",
        "context",
        "into_inner",
    ];
    NAMES.contains(&name)
}
