//! 언어에 원래 있는 함수·메서드 이름. 앞에 붙은 것이 무엇인지 끝내 모를 때 이 이름이면 잇지 않는다(spec/02 4.16절).

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

const TABLE: &[(&str, &str)] = &[
    (
        "js",
        "require fetch setTimeout setInterval clearTimeout clearInterval queueMicrotask structuredClone parseInt parseFloat isNaN isFinite \
         encodeURIComponent decodeURIComponent encodeURI decodeURI alert confirm prompt requestAnimationFrame cancelAnimationFrame String \
         Number Boolean Array Object Symbol BigInt Map Set WeakMap WeakSet Date Error TypeError RangeError RegExp Promise Proxy URL push \
         pop shift unshift slice splice concat join reverse sort indexOf lastIndexOf includes find findIndex findLast findLastIndex filter \
         map forEach reduce reduceRight some every flat flatMap fill keys values entries at with toSorted toReversed toSpliced copyWithin \
         from of isArray charAt charCodeAt codePointAt split replace replaceAll trim trimStart trimEnd padStart padEnd startsWith endsWith \
         substring substr match matchAll search repeat toLowerCase toUpperCase toString toFixed toLocaleString normalize localeCompare get \
         set has delete add clear size then catch finally all race any allSettled resolve reject call apply bind test exec assign freeze \
         fromEntries getPrototypeOf defineProperty hasOwnProperty hasOwn stringify parse log warn error info debug getTime toISOString now \
         abs floor ceil round max min random sqrt pow next return throw write end on once off emit addEventListener removeEventListener \
         dispatchEvent preventDefault stopPropagation querySelector querySelectorAll getElementById getAttribute setAttribute \
         removeAttribute appendChild append remove createElement focus blur click closest contains getBoundingClientRect scrollTo \
         scrollIntoView json text blob arrayBuffer abort describe it expect suite before after beforeEach afterEach beforeAll afterAll \
         setup teardown Event CustomEvent MouseEvent KeyboardEvent PointerEvent WheelEvent InputEvent MessageEvent DragEvent ResizeObserver \
         MutationObserver IntersectionObserver AbortController FormData Blob File FileReader Headers Request Response Image Audio Worker \
         WebSocket TextEncoder TextDecoder URLSearchParams Uint8Array Uint16Array Uint32Array Int32Array Float32Array Float64Array \
         ArrayBuffer DataView DOMRect DOMParser Console UTC acos acosh anchor arguments asIntN asUintN asin asinh assert atan atan2 atanh \
         big blink bold buffer byteLength byteOffset caller captureStackTrace cbrt clz32 compile construct context cos cosh count \
         countReset create createTask defineProperties deleteProperty description difference dir dirxml drop escape exp expm1 f16round \
         fixed fontcolor fontsize for fromAsync fromBase64 fromCharCode fromCodePoint fromHex fround getDate getDay getFullYear getHours \
         getMilliseconds getMinutes getMonth getOrInsert getOrInsertComputed getOwnPropertyDescriptor getOwnPropertyDescriptors \
         getOwnPropertyNames getOwnPropertySymbols getSeconds getTimezoneOffset getUTCDate getUTCDay getUTCFullYear getUTCHours \
         getUTCMilliseconds getUTCMinutes getUTCMonth getUTCSeconds getYear group groupBy groupCollapsed groupEnd hypot imul intersection \
         is isDisjointFrom isError isExtensible isFrozen isInteger isPrototypeOf isRawJSON isSafeInteger isSealed isSubsetOf isSupersetOf \
         isWellFormed italics keyFor length link log10 log1p log2 ownKeys prepareStackTrace preventExtensions profile profileEnd \
         propertyIsEnumerable prototype raw rawJSON seal setDate setFromBase64 setFromHex setFullYear setHours setMilliseconds setMinutes \
         setMonth setPrototypeOf setSeconds setTime setUTCDate setUTCFullYear setUTCHours setUTCMilliseconds setUTCMinutes setUTCMonth \
         setUTCSeconds setYear sign sin sinh small strike sub subarray sup symmetricDifference table take tan tanh time timeEnd timeLog \
         timeStamp toArray toBase64 toDateString toExponential toGMTString toHex toJSON toLocaleDateString toLocaleLowerCase \
         toLocaleTimeString toLocaleUpperCase toPrecision toTimeString toUTCString toWellFormed trace trimLeft trimRight trunc try union \
         valueOf withResolvers",
    ),
    (
        "python",
        "abs all any ascii bin bool breakpoint bytearray bytes callable chr classmethod compile complex delattr dict dir divmod enumerate \
         eval exec filter float format frozenset getattr globals hasattr hash help hex id input int isinstance issubclass iter len list \
         locals map max memoryview min next object oct open ord pow print property range repr reversed round set setattr slice sorted \
         staticmethod str sum super tuple type vars zip append extend insert remove pop clear index count sort reverse copy get items keys \
         values update setdefault popitem fromkeys add discard union intersection difference symmetric_difference issubset issuperset \
         capitalize casefold center encode decode endswith startswith expandtabs find rfind isalnum isalpha isdigit islower isspace isupper \
         join ljust lower lstrip partition replace rindex rjust rpartition rsplit rstrip split splitlines strip swapcase title translate \
         upper zfill read readline readlines write writelines close flush seek tell truncate fileno exists is_file is_dir mkdir glob rglob \
         iterdir unlink rename resolve read_text write_text read_bytes write_bytes group groups groupdict match search findall finditer sub \
         fullmatch strftime isoformat timestamp send throw result done cancel acquire release start run wait put submit ArithmeticError \
         AssertionError AttributeError BaseException BaseExceptionGroup BlockingIOError BrokenPipeError BufferError BytesWarning \
         ChildProcessError ConnectionAbortedError ConnectionError ConnectionRefusedError ConnectionResetError DeprecationWarning EOFError \
         Ellipsis EncodingWarning EnvironmentError Exception ExceptionGroup FileExistsError FileNotFoundError FloatingPointError \
         FutureWarning GeneratorExit IOError ImportError ImportWarning IndentationError IndexError InterruptedError IsADirectoryError \
         KeyError KeyboardInterrupt LookupError MemoryError ModuleNotFoundError NameError NotADirectoryError NotImplemented \
         NotImplementedError OSError OverflowError PendingDeprecationWarning PermissionError ProcessLookupError PythonFinalizationError \
         RecursionError ReferenceError ResourceWarning RuntimeError RuntimeWarning StopAsyncIteration StopIteration SyntaxError \
         SyntaxWarning SystemError SystemExit TabError TimeoutError TypeError UnboundLocalError UnicodeDecodeError UnicodeEncodeError \
         UnicodeError UnicodeTranslateError UnicodeWarning UserWarning ValueError Warning ZeroDivisionError add_note aiter anext args \
         as_integer_ratio bit_count bit_length c_contiguous cast conjugate contiguous denominator difference_update f_contiguous format_map \
         from_bytes from_number fromhex gi_code gi_frame gi_running gi_suspended gi_yieldfrom imag intersection_update is_integer isascii \
         isdecimal isdisjoint isidentifier isnumeric isprintable istitle itemsize maketrans nbytes ndim numerator obj readonly real \
         removeprefix removesuffix resize shape step stop strides suboffsets symmetric_difference_update to_bytes tobytes tolist toreadonly \
         with_traceback",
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
         protected module_function lambda proc loop catch throw format sprintf rand sleep gets new class is_a kind_of instance_of \
         respond_to send public_send method tap then freeze dup clone nil to_s to_i to_f to_a to_h to_sym inspect each each_with_index \
         each_with_object each_slice each_cons map flat_map collect select filter reject find detect find_index inject reduce sum count min \
         max min_by max_by sort sort_by group_by partition zip uniq compact flatten reverse rotate first last push pop shift unshift insert \
         delete delete_at delete_if keep_if clear concat include any all none one empty size length keys values key value fetch dig store \
         merge update transform_values transform_keys has_key join split strip chomp chop sub gsub match scan start_with end_with upcase \
         downcase capitalize index slice call open read write close puts nil? abort abs abs2 alias_method all? allbits? allocate ancestors \
         angle any? anybits? append append_features arg arity ascii_only? assoc at at_exit attr autoload autoload? b backtrace \
         backtrace_locations begin between? binding bit_length block_given? bsearch bsearch_index bytes bytesize byteslice caller \
         caller_locations capitalize! captures casecmp casecmp? casefold? cause ceil center chain chars chomp! chop! chr chunk chunk_while \
         clamp class_eval class_exec class_variable_defined? class_variable_get class_variable_set class_variables codepoints coerce \
         collect! collect_concat combination compact! compare_by_identity compare_by_identity? conj conjugate const_defined? const_get \
         const_missing const_set constants cover? crypt curry cycle default default_proc define_method define_singleton_method delete! \
         delete_prefix delete_prefix! delete_suffix delete_suffix! denominator deprecate_constant difference digits display div divmod \
         downcase! downto drop drop_while dump each_byte each_char each_codepoint each_entry each_grapheme_cluster each_index each_key \
         each_line each_pair each_value empty? encode encode! encoding end end_with? entries enum_for eql? equal? eval even? exception \
         exclude_end? exec exit exit! extend_object extended fail fdiv feed fetch_values fill filter! find_all finite? fixed_encoding? \
         flatten! floor force_encoding fork frozen? full_message gcd gcdlcm getbyte global_variables grapheme_clusters grep grep_v gsub! \
         has_key? has_value? hash hex i id2name imag imaginary include? included included_modules infinite? initialize_clone \
         initialize_copy initialize_dup instance_eval instance_exec instance_method instance_methods instance_of? \
         instance_variable_defined? instance_variable_get instance_variable_set instance_variables integer? intern invert is_a? iterator? \
         itself key? kind_of? lambda? lazy lcm lines ljust local_variables lstrip lstrip! magnitude map! match? member? members merge! \
         message method_added method_defined? method_missing method_removed method_undefined methods minmax minmax_by module_eval \
         module_exec modulo name named_captures names nan? negative? next next! next_float next_values nobits? none? nonzero? numerator \
         object_id oct odd? offset one? options ord original_name owner pack parameters peek peek_values permutation phase polar positive? \
         post_match pow pre_match pred prepend_features prepended prev_float printf private_class_method private_constant \
         private_instance_methods private_method_defined? private_methods product protected_instance_methods protected_method_defined? \
         protected_methods public_class_method public_constant public_instance_method public_instance_methods public_method \
         public_method_defined? public_methods putc quo rassoc rationalize readline readlines real real? receiver rect rectangular refine \
         regexp rehash reject! remainder remove_class_variable remove_const remove_instance_variable remove_method repeated_combination \
         repeated_permutation replace respond_to? respond_to_missing? reverse! reverse_each rewind rindex rjust rotate! round rpartition \
         rstrip rstrip! sample scrub scrub! select! set_backtrace set_trace_func setbyte shuffle shuffle! singleton_class singleton_class? \
         singleton_method singleton_method_added singleton_method_removed singleton_method_undefined singleton_methods slice! slice_after \
         slice_before slice_when sort! sort_by! source source_location spawn squeeze squeeze! srand start_with? step string strip! sub! \
         succ succ! super_method superclass swapcase swapcase! syscall system taint tainted? take take_while test times to_ary to_c to_enum \
         to_hash to_int to_proc to_r to_str tr tr! tr_s tr_s! trace_var transform_keys! transform_values! transpose trap truncate trust \
         unbind undef_method undump unicode_normalize unicode_normalize! unicode_normalized? union uniq! unpack unpack1 untaint untrace_var \
         untrust untrusted? upcase! upto using valid_encoding? value? values_at warn with_index with_object yield yield_self zero?",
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
         concat insert remove sort pack open close read write lines seek flush popen tmpfile input output setvbuf getenv clock date time \
         difftime execute exit rename tmpname setlocale abs ceil floor sqrt sin cos tan asin acos atan exp log pow fmod modf max min random \
         randomseed huge ult tointeger create resume yield wrap status running isyieldable traceback getinfo getlocal sethook gethook \
         getupvalue setupvalue getregistry codepoint codes offset charpattern dump",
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

/// C 표준과 POSIX가 정한 함수. 조건을 달아 매크로로 가리는 것은 이런 것이다(`#ifdef _WIN32`의 `#define close closesocket`).
static LIBC: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "abort abs accept access acos alarm aligned_alloc asctime asin assert atan atan2 atexit atof atoi atol atoll basename bind bsearch \
     calloc cbrt ceil chdir chmod chown clearerr clock clock_gettime clock_nanosleep close closedir connect copysign cos cosh creat ctime \
     dirname dlclose dlerror dlopen dlsym dup dup2 environ erf errno execl execlp execv execve execvp exit exp fabs fchmod fchown fclose \
     fcntl fdatasync fdopen feof ferror fflush ffs fgetc fgetpos fgets fileno floor flockfile fmax fmin fmod fopen fork fprintf fputc \
     fputs fread free freeaddrinfo freopen frexp fscanf fseek fseeko fsetpos fstat fsync ftell ftello ftruncate ftrylockfile \
     funlockfile fwrite gai_strerror getaddrinfo getc getchar getcwd getegid getenv geteuid getgid gethostbyname gethostname getline \
     getnameinfo getopt getpeername getpgrp getpid getppid getpwnam getpwuid getrlimit getrusage getsockname getsockopt gettimeofday \
     getuid gmtime gmtime_r htonl htons hypot if_indextoname if_nametoindex index inet_addr inet_ntoa inet_ntop inet_pton ioctl isalnum \
     isalpha isascii isatty isblank iscntrl isdigit isfinite isgraph isinf islower isnan isprint ispunct isspace isupper isxdigit kill \
     labs ldexp link listen localtime localtime_r log log10 log2 longjmp lround lrint lseek lstat madvise malloc memccpy memchr memcmp \
     memcpy memmove memset mkdir mkfifo mkstemp mktime mlock mmap modf mprotect msync munmap nanosleep ntohl ntohs offsetof open opendir \
     pathconf pause pclose perror pipe poll popen posix_fadvise posix_memalign pow pread printf pthread_attr_init pthread_cond_broadcast \
     pthread_cond_destroy pthread_cond_init pthread_cond_signal pthread_cond_timedwait pthread_cond_wait pthread_create pthread_detach \
     pthread_equal pthread_exit pthread_getspecific pthread_join pthread_key_create pthread_kill pthread_mutex_destroy \
     pthread_mutex_init pthread_mutex_lock pthread_mutex_trylock pthread_mutex_unlock pthread_once pthread_self pthread_setspecific \
     putc putchar putenv puts pwrite qsort raise rand rand_r random read readdir readlink readv realloc realpath recv recvfrom recvmsg \
     remove rename rewind rint rmdir round scanf sched_yield seekdir select sem_destroy sem_init sem_post sem_wait send sendmsg sendto \
     setenv setgid setjmp setlocale setpgid setrlimit setsid setsockopt setuid setvbuf shutdown sigaction sigaddset sigdelset \
     sigemptyset sigfillset signal sigprocmask sin sinh sleep snprintf socket socketpair sprintf sqrt srand srandom sscanf stat \
     static_assert strcasecmp strcat strchr strcmp strcoll strcpy strcspn strdup strerror strerror_r strftime strlen strncasecmp \
     strncat strncmp strncpy strndup strnlen strpbrk strrchr strsep strsignal strspn strstr strtod strtof strtok strtok_r strtol strtold \
     strtoll strtoul strtoull symlink sync sysconf system tan tanh tcgetattr tcsetattr time timegm times tmpfile tmpnam tolower toupper \
     trunc truncate ttyname umask uname ungetc unlink unsetenv usleep utime utimes va_copy vfprintf vprintf vscanf vsnprintf vsprintf \
     wait waitpid write writev"
        .split_whitespace()
        .collect()
});

/// 표준 C·C++와 POSIX의 헤더인가. 그 이름들은 `in_libc`가 안다.
pub fn is_std_header(path: &str) -> bool {
    let c = [
        "assert",
        "complex",
        "ctype",
        "errno",
        "fenv",
        "float",
        "inttypes",
        "iso646",
        "limits",
        "locale",
        "math",
        "setjmp",
        "signal",
        "stdalign",
        "stdarg",
        "stdatomic",
        "stdbool",
        "stddef",
        "stdint",
        "stdio",
        "stdlib",
        "stdnoreturn",
        "string",
        "tgmath",
        "threads",
        "time",
        "uchar",
        "wchar",
        "wctype",
        "unistd",
        "pthread",
        "dirent",
        "fcntl",
        "netdb",
        "dlfcn",
        "poll",
        "strings",
        "malloc",
        "alloca",
        "memory",
        "getopt",
        "semaphore",
    ];
    let near = ["sys/", "netinet/", "arpa/", "net/"];
    !path.contains(['.', '/'])
        || path.strip_suffix(".h").is_some_and(|p| c.contains(&p))
        || near.iter().any(|d| path.starts_with(d))
}

pub fn in_libc(name: &str) -> bool {
    LIBC.contains(name)
}

/// 어떤 객체에나 원래 있는 메서드.
pub fn on_all(family: &str, name: &str) -> bool {
    match family {
        "python" => name.starts_with("__"),
        "js" => matches!(
            name,
            "toString" | "valueOf" | "hasOwnProperty" | "isPrototypeOf" | "toLocaleString"
        ),
        "php" => false,
        // Ruby의 Object와 Kernel
        "ruby" => matches!(
            name,
            "abort"
                | "at_exit"
                | "binding"
                | "caller"
                | "catch"
                | "class"
                | "clone"
                | "define_singleton_method"
                | "display"
                | "dup"
                | "enum_for"
                | "eval"
                | "exec"
                | "exit"
                | "extend"
                | "fail"
                | "fork"
                | "format"
                | "freeze"
                | "frozen?"
                | "gets"
                | "hash"
                | "inspect"
                | "instance_eval"
                | "instance_exec"
                | "instance_of?"
                | "instance_variable_get"
                | "instance_variable_set"
                | "is_a?"
                | "itself"
                | "kind_of?"
                | "lambda"
                | "load"
                | "loop"
                | "method"
                | "methods"
                | "nil?"
                | "object_id"
                | "open"
                | "p"
                | "pp"
                | "print"
                | "printf"
                | "proc"
                | "public_send"
                | "putc"
                | "puts"
                | "raise"
                | "rand"
                | "readline"
                | "readlines"
                | "require"
                | "require_relative"
                | "respond_to?"
                | "select"
                | "send"
                | "singleton_class"
                | "sleep"
                | "spawn"
                | "sprintf"
                | "srand"
                | "syscall"
                | "system"
                | "tap"
                | "test"
                | "then"
                | "throw"
                | "to_enum"
                | "to_s"
                | "trap"
                | "warn"
                | "yield_self"
        ),
        _ => is_builtin(family, name),
    }
}

/// 안의 것을 바로 쓸 수 있는 껍질. 이름이 같은 우리 타입이 있으면 그것이 먼저다.
pub fn derefs(family: &str, name: &str) -> bool {
    match family {
        "rust" => matches!(
            name,
            "Arc"
                | "Rc"
                | "Box"
                | "Cow"
                | "Pin"
                | "MutexGuard"
                | "RwLockReadGuard"
                | "RwLockWriteGuard"
                | "Ref"
                | "RefMut"
                | "LazyLock"
                | "LazyCell"
        ),
        "js" => matches!(
            name,
            "Readonly"
                | "Partial"
                | "Required"
                | "NonNullable"
                | "Awaited"
                | "Pick"
                | "Omit"
                | "Extract"
                | "Exclude"
                | "NoInfer"
        ),
        "python" => matches!(
            name,
            "Annotated" | "Final" | "ClassVar" | "Optional" | "Type" | "type"
        ),
        "csharp" => name == "Nullable",
        "dart" => name == "FutureOr",
        _ => false,
    }
}

/// 안의 것을 바로 쓰는 껍질에도 있는 메서드.
pub fn of_shell(shell: &str, name: &str) -> bool {
    let common = matches!(name, "clone" | "clone_from" | "as_ref");
    match shell {
        "Arc" | "Rc" => common,
        "Box" => common || name == "as_mut",
        "Cow" => common || matches!(name, "into_owned" | "to_mut" | "is_borrowed" | "is_owned"),
        "Pin" => {
            common
                || matches!(
                    name,
                    "as_mut" | "as_deref_mut" | "get_ref" | "get_mut" | "into_ref" | "set"
                )
        }
        _ => false,
    }
}

/// 안의 것의 메서드를 바로 부를 수 없는 Rust의 타입.
pub fn closed(name: &str) -> bool {
    matches!(
        name,
        "[]" | "()"
            | "Option"
            | "Result"
            | "Vec"
            | "VecDeque"
            | "HashMap"
            | "BTreeMap"
            | "HashSet"
            | "BTreeSet"
            | "BinaryHeap"
            | "LinkedList"
            | "IndexMap"
            | "Cell"
            | "RefCell"
            | "UnsafeCell"
            | "OnceCell"
            | "OnceLock"
            | "Mutex"
            | "RwLock"
            | "Weak"
            | "PhantomData"
            | "NonNull"
            | "MaybeUninit"
            | "Poll"
            | "Sender"
            | "Receiver"
            | "JoinHandle"
            | "Iter"
            | "Range"
    )
}

/// 껍질을 벗겨 안의 것을 돌려주는 메서드와 필드.
pub fn unwraps(name: &str) -> bool {
    matches!(
        name,
        "unwrap"
            | "expect"
            | "unwrap_or_default"
            | "unwrap_or_else"
            | "unwrap_or"
            | "borrow"
            | "borrow_mut"
            | "get"
            | "orElse"
            | "orElseThrow"
            | "orElseGet"
            | "getOrThrow"
            | "getOrNull"
            | "getOrElse"
            | "result"
            | "value"
            | "Value"
            | "Result"
            | "current"
            | "into_inner"
            | "wrappedValue"
            | "first"
            | "last"
            | "pop"
            | "next"
            | "join"
            | "await"
            | "read"
            | "write"
            | "blocking_lock"
            | "get_or_init"
            | "get_mut"
    )
}

/// 더 나뉘지 않는 타입의 갈래.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Prim {
    Str,
    Num,
    Bool,
}

/// 글자·수·참거짓을 뜻하는 타입 이름인가. `#`으로 시작하는 것은 리터럴이다.
pub fn prim(name: &str) -> Option<Prim> {
    Some(match name {
        "#s" | "str" | "string" | "String" | "NSString" | "CharSequence" | "string_view"
        | "std::string" | "StringProtocol" => Prim::Str,
        "#b" | "bool" | "boolean" | "Boolean" | "Bool" | "BOOL" => Prim::Bool,
        "#n" | "int" | "Int" | "Integer" | "long" | "Long" | "short" | "Short" | "byte"
        | "Byte" | "float" | "Float" | "double" | "Double" | "decimal" | "Decimal" | "number"
        | "Number" | "num" | "char" | "Char" | "wchar_t" | "NSInteger" | "NSUInteger"
        | "CGFloat" | "size_t" | "usize" | "isize" | "u8" | "u16" | "u32" | "u64" | "u128"
        | "i8" | "i16" | "i32" | "i64" | "i128" | "f32" | "f64" | "uint" | "ULong" | "UInt"
        | "UByte" | "UShort" | "longlong" | "longdouble" | "unsigned" | "unsignedchar"
        | "unsignedshort" | "unsignedlong" | "unsignedlonglong" => Prim::Num,
        n if n
            .strip_prefix("uint")
            .or_else(|| n.strip_prefix("int"))
            .is_some_and(|r| r.trim_end_matches("_t").chars().all(|c| c.is_ascii_digit())) =>
        {
            Prim::Num
        }
        _ => return None,
    })
}

/// Java의 수 타입: 넓은 정도와, 껍질(`Integer`)에 담은 것인지.
fn java_number(name: &str) -> Option<(u8, bool)> {
    Some(match name {
        "byte" => (0, false),
        "short" => (1, false),
        "char" => (1, false),
        "int" => (2, false),
        "long" => (3, false),
        "float" => (4, false),
        "double" => (5, false),
        "Byte" => (0, true),
        "Short" | "Character" => (1, true),
        "Integer" => (2, true),
        "Long" => (3, true),
        "Float" => (4, true),
        "Double" => (5, true),
        _ => return None,
    })
}

/// Java에서 `from`인 수를 `to`를 받는 자리에 넣을 수 있는가. 수가 아니면 `None`.
/// 껍질에 담은 뒤에는 넓히지 못한다(`int`를 `Long`에 넣지 못한다).
pub fn java_widens(from: &str, to: &str) -> Option<bool> {
    let ((a, _), (b, boxed)) = (java_number(from)?, java_number(to)?);
    let letter = |n: &str| matches!(n, "char" | "Character");
    Some(match boxed {
        true => a == b && letter(from) == letter(to),
        false => letter(from) == letter(to) && a == b || a < b && !letter(to),
    })
}

/// Java의 기본 타입(`int`)인가.
pub fn java_basic(name: &str) -> bool {
    name == "boolean" || java_number(name).is_some_and(|(_, boxed)| !boxed)
}

/// 수 타입에 붙어 있는 상수(`Float.NaN`, `int.MaxValue`)의 타입.
pub fn constant_of<'a>(family: &str, owner: &'a str, name: &str) -> Option<&'a str> {
    if !matches!(family, "jvm" | "csharp") || !name.starts_with(char::is_uppercase) {
        return None;
    }
    if family == "jvm" && matches!(name, "SIZE" | "BYTES" | "SIZE_BITS" | "SIZE_BYTES") {
        return prim(owner).map(|_| "int");
    }
    match (owner, name) {
        (_, "TYPE") => None,
        ("Integer", _) => Some("int"),
        ("Long", _) => Some("long"),
        ("Short", _) => Some("short"),
        ("Byte", _) => Some("byte"),
        ("Float", _) => Some("float"),
        ("Double", _) => Some("double"),
        ("string" | "String", "Empty") => Some(owner),
        _ => (prim(owner) == Some(Prim::Num)).then_some(owner),
    }
}

/// 표준 타입 `name`이 겸하는 표준 타입들. `[]`는 목록을, `Dictionary`는 사전을 적은 것이다.
pub fn stands_for(family: &str, name: &str) -> &'static [&'static str] {
    match (family, name) {
        ("jvm", "[]" | "List" | "MutableList" | "ArrayList" | "LinkedList") => &[
            "Iterable",
            "Collection",
            "List",
            "MutableList",
            "MutableCollection",
            "MutableIterable",
            "Array",
            "Seq",
            "IterableOnce",
        ],
        ("jvm", "Set" | "MutableSet" | "HashSet" | "LinkedHashSet" | "TreeSet") => &[
            "Iterable",
            "Collection",
            "Set",
            "MutableSet",
            "MutableCollection",
        ],
        ("jvm", "Collection" | "MutableCollection" | "Queue" | "Deque" | "Seq") => {
            &["Iterable", "Collection", "IterableOnce"]
        }
        ("jvm", "Dictionary" | "MutableMap" | "HashMap" | "LinkedHashMap" | "TreeMap") => {
            &["Map", "MutableMap"]
        }
        ("jvm", "String" | "#s") => &["CharSequence", "Comparable"],
        (
            "jvm",
            "Integer" | "Long" | "Short" | "Byte" | "Double" | "Float" | "BigDecimal"
            | "BigInteger",
        ) => &["Number", "Comparable"],
        // `ImmutableList`, `CopyOnWriteArrayList`, `EnumMap`처럼 이름 끝이 무엇인지 말해 준다.
        ("jvm", n) if n.ends_with("List") => stands_for("jvm", "List"),
        ("jvm", "BitSet" | "ResultSet" | "CharSet") => &[],
        ("jvm", n) if n.ends_with("Multimap") && n != "Multimap" => &["Multimap"],
        ("jvm", n) if n.ends_with("Multiset") => &["Multiset", "Iterable", "Collection"],
        ("jvm", n) if n.ends_with("Table") && n != "Table" => &["Table"],
        ("jvm", n) if n.ends_with("Set") => stands_for("jvm", "Set"),
        ("jvm", n) if n.ends_with("Map") && n != "Map" => stands_for("jvm", "HashMap"),
        ("jvm", n) if n.ends_with("Exception") => &["Throwable", "Exception"],
        ("jvm", n) if n.ends_with("Error") => &["Throwable", "Error"],
        ("csharp", n) if n.ends_with("Exception") => &["Exception"],
        ("dart", "int" | "double") => &["num", "Comparable"],
        ("dart", "String" | "#s") => &["Comparable", "Pattern"],
        ("dart", "[]") => &["List", "Set", "Iterable"],
        ("dart", "List" | "Set" | "Queue") => &["Iterable"],
        ("dart", "Dictionary" | "HashMap" | "LinkedHashMap" | "SplayTreeMap") => &["Map"],
        ("csharp", "[]" | "List" | "IList") => &[
            "IEnumerable",
            "ICollection",
            "IList",
            "IReadOnlyList",
            "IReadOnlyCollection",
        ],
        ("csharp", "HashSet" | "SortedSet" | "ISet") => {
            &["IEnumerable", "ICollection", "ISet", "IReadOnlyCollection"]
        }
        ("csharp", "Dictionary" | "SortedDictionary" | "ConcurrentDictionary" | "IDictionary") => {
            &[
                "IEnumerable",
                "ICollection",
                "IDictionary",
                "IReadOnlyDictionary",
                "IReadOnlyCollection",
            ]
        }
        (
            "csharp",
            "ICollection"
            | "IReadOnlyList"
            | "IReadOnlyCollection"
            | "IReadOnlyDictionary"
            | "IQueryable"
            | "IOrderedEnumerable"
            | "IGrouping"
            | "Queue"
            | "Stack",
        ) => &["IEnumerable", "IReadOnlyCollection"],
        ("apple", "[]" | "Array") => &[
            "Array",
            "Sequence",
            "Collection",
            "MutableCollection",
            "BidirectionalCollection",
            "RandomAccessCollection",
            "RangeReplaceableCollection",
        ],
        ("apple", "Set" | "Dictionary") => &["Sequence", "Collection"],
        ("ruby", "[]") => &["Array", "Enumerable"],
        ("ruby", "Dictionary") => &["Hash", "Enumerable"],
        ("ruby", "#s") => &["String", "Comparable"],
        ("ruby", "#n") => &["Integer", "Numeric", "Comparable", "Float", "Fixnum"],
        _ => &[],
    }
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
        "try_lock",
        "get_mut",
        "with_context",
        "blocking_lock",
        "as_deref_mut",
        "orElse",
        "orElseThrow",
        "orElseGet",
        "getOrThrow",
        "getOrNull",
        "getOrElse",
        "result",
        "first",
        "last",
        "next",
        "pop",
        "join",
        "get_or_init",
        "filter",
        "iter",
        "iter_mut",
        "into_iter",
        "values",
    ];
    NAMES.contains(&name)
}

/// 열쇠와 값을 담는 타입.
pub fn is_map(name: &str) -> bool {
    matches!(
        name,
        "Map"
            | "HashMap"
            | "BTreeMap"
            | "TreeMap"
            | "SortedMap"
            | "NavigableMap"
            | "Dictionary"
            | "SortedDictionary"
            | "ReadonlyMap"
            | "Record"
            | "Dict"
            | "dict"
            | "defaultdict"
            | "OrderedDict"
            | "IDictionary"
            | "IReadOnlyDictionary"
            | "map"
            | "unordered_map"
            | "IndexMap"
            | "Mapping"
            | "MutableMapping"
            | "MutableMap"
            | "LinkedHashMap"
            | "ConcurrentHashMap"
            | "ConcurrentMap"
            | "ConcurrentDictionary"
            | "WeakMap"
            | "NSDictionary"
            | "NSMutableDictionary"
    )
}

/// 값 둘을 묶은 타입.
pub fn is_pair(name: &str) -> bool {
    matches!(
        name,
        "()" | "Pair"
            | "pair"
            | "tuple"
            | "Tuple"
            | "Entry"
            | "MapEntry"
            | "KeyValuePair"
            | "ValueTuple"
    )
}

/// 목록이나 감싼 것의 기본 함수가 넘겨받은 함수에 무엇을 넘기는가.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hands {
    /// 원소. 뒤의 것(순번 등)은 모른다.
    Item,
    /// 순번, 원소.
    IndexItem,
    /// 모으는 값, 원소.
    FoldItem,
    /// 원소, 모으는 값.
    ItemFold,
    /// 원소 둘.
    Two,
    Key,
    Value,
}

pub fn hands(family: &str, name: &str) -> Option<Hands> {
    use Hands::*;
    Some(match name {
        "forEachIndexed" | "mapIndexed" | "filterIndexed" | "onEachIndexed" => IndexItem,
        "foldRight" | "reduceRight" if family == "jvm" => ItemFold,
        "reduce" | "fold" | "foldLeft" | "inject" | "Aggregate" | "scan" | "reduceRight"
        | "reduceLeft" | "foldl" | "try_fold" => FoldItem,
        "each_with_object" => ItemFold,
        "sort" | "Sort" | "sorted" | "sortWith" | "sortedWith" | "toSorted"
        | "sort_unstable_by" | "sort_by" | "max_by" | "min_by" | "dedup_by" | "maxWith"
        | "minWith" => Two,
        "mapKeys" | "mapValues" | "filterKeys" | "filterValues" | "each_key" | "each_value"
        | "transform_values" | "computeIfAbsent" | "computeIfPresent" => match name {
            "filterKeys" | "each_key" | "computeIfAbsent" => Key,
            "mapKeys" | "mapValues" if family == "jvm" => Item,
            "computeIfPresent" => IndexItem,
            _ => Value,
        },
        "forEach" | "ForEach" | "for_each" | "foreach" | "each" | "map" | "Select" | "collect"
        | "flatMap" | "SelectMany" | "flat_map" | "mapNotNull" | "compactMap" | "filter_map"
        | "find_map" | "map_while" | "filter" | "filterNot" | "Where" | "where" | "select"
        | "reject" | "retain" | "removeIf" | "RemoveAll" | "removeAll" | "delete_if"
        | "keep_if" | "find" | "Find" | "FindAll" | "FindIndex" | "findLast" | "findIndex"
        | "find_index" | "detect" | "firstOrNull" | "lastOrNull" | "singleOrNull" | "first"
        | "last" | "single" | "firstWhere" | "lastWhere" | "singleWhere" | "First"
        | "FirstOrDefault" | "Last" | "LastOrDefault" | "Single" | "SingleOrDefault"
        | "indexOfFirst" | "indexOfLast" | "firstIndex" | "position" | "any" | "Any" | "all"
        | "All" | "none" | "every" | "some" | "exists" | "forall" | "contains" | "anyMatch"
        | "allMatch" | "noneMatch" | "allSatisfy" | "count" | "Count" | "sum" | "Sum" | "sumOf"
        | "Max" | "Min" | "Average" | "maxBy" | "minBy" | "maxByOrNull" | "minByOrNull"
        | "maxOf" | "minOf" | "maxOfOrNull" | "max_by_key" | "min_by_key" | "sortBy"
        | "sortedBy" | "sortByDescending" | "sortedByDescending" | "sort_by_key"
        | "sort_by_cached_key" | "OrderBy" | "ThenBy" | "OrderByDescending"
        | "ThenByDescending" | "groupBy" | "group_by" | "GroupBy" | "partition" | "associate"
        | "associateBy" | "associateWith" | "ToDictionary" | "uniq" | "distinctBy"
        | "DistinctBy" | "takeWhile" | "TakeWhile" | "take_while" | "dropWhile" | "SkipWhile"
        | "skip_while" | "skipWhile" | "peek" | "inspect" | "onEach" | "doOnNext" | "subscribe"
        | "and_then" | "is_some_and" | "is_ok_and" | "is_none_or" | "map_or" | "ifPresent"
        | "ifPresentOrElse" | "then" | "thenApply" | "thenAccept" | "thenCompose" | "mapToInt"
        | "mapToLong" | "mapToDouble" | "mapToObj" | "forEachOrdered" | "each_with_index"
        | "flat_each" | "filterMap" | "tap" | "foreachEntry" | "joinToString" | "sum_by"
        | "each_entry" | "reverse_each" | "expand" | "chunk_while" | "prefix" => Item,
        _ => return None,
    })
}

/// 목록이나 감싼 것의 기본 함수가 돌려주는 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gives {
    /// 같은 것을 담은 목록.
    Same,
    /// 원소 하나.
    One,
    /// 원소 하나를 담은 껍질(`Optional`).
    Maybe,
    /// 순번과 원소를 묶은 것의 목록.
    Indexed,
    /// 원소와 순번을 묶은 것의 목록.
    IndexedAfter,
    /// 원소와 인자의 원소를 묶은 것의 목록.
    Zipped,
    /// 같은 것을 담은 두 목록을 묶은 것.
    Halves,
    /// 담은 목록들을 이은 것.
    Joined,
    Keys,
    Values,
    /// 열쇠와 값을 묶은 것의 목록.
    Entries,
    /// 넘긴 함수가 돌려준 것의 목록.
    Mapped,
    /// 넘긴 함수가 돌려준 목록을 이은 것.
    Flat,
}

pub fn gives(family: &str, name: &str) -> Option<Gives> {
    use Gives::*;
    // Rust에서 하나를 꺼내는 함수는 `Option`을 돌려준다.
    let one = if family == "rust" { Maybe } else { One };
    Some(match name {
        "filter" | "filterNot" | "sorted" | "sortedBy" | "sortedWith" | "sortedByDescending"
        | "sortedDescending" | "sortBy" | "sort_by" | "sort" | "toSorted" | "takeLast"
        | "takeWhile" | "dropLast" | "drop" | "dropWhile" | "dropFirst" | "skip" | "limit"
        | "distinct" | "distinctBy" | "uniq" | "reversed" | "reverse" | "toReversed" | "rev"
        | "toList" | "toMutableList" | "toSet" | "toMutableSet" | "toArray" | "toTypedArray"
        | "toSeq" | "toVector" | "asSequence" | "asIterable" | "asReversed" | "stream"
        | "parallelStream" | "sequential" | "iter" | "into_iter" | "iter_mut" | "cloned"
        | "copied" | "peekable" | "step_by" | "skip_while" | "take_while" | "chain" | "inspect"
        | "by_ref" | "cycle" | "fuse" | "Where" | "OrderBy" | "OrderByDescending" | "ThenBy"
        | "ThenByDescending" | "Skip" | "Take" | "SkipWhile" | "TakeWhile" | "Distinct"
        | "Reverse" | "ToList" | "ToArray" | "ToHashSet" | "AsEnumerable" | "AsQueryable"
        | "Concat" | "Union" | "Append" | "FindAll" | "concat" | "slice" | "plus" | "onEach"
        | "shuffled" | "shuffle" | "compact" | "select" | "reject" | "to_a" | "freeze" | "lazy"
        | "begin" | "end" | "cbegin" | "cend" | "where" | "followedBy" | "prefix" | "suffix"
        | "unmodifiable" | "each" | "tail" | "init" | "chunkedBy" | "iterator" | "listIterator"
        | "filterNotNull" | "requireNoNulls" | "orEmpty" | "subList" | "drain" | "as_slice"
        | "to_vec" | "collectAsList" => Same,
        "take" if family != "rust" => Same,
        "find" | "first" | "last" | "headOption" | "lastOption" | "findFirst" | "findAny"
        | "max" | "min" | "maxBy" | "minBy"
            if family == "jvm"
                && matches!(name, "headOption" | "lastOption" | "findFirst" | "findAny") =>
        {
            Maybe
        }
        "find" | "first" | "last" | "firstOrNull" | "lastOrNull" | "single" | "singleOrNull"
        | "findLast" | "elementAt" | "elementAtOrNull" | "getOrNull" | "random" | "maxBy"
        | "minBy" | "maxByOrNull" | "minByOrNull" | "maxWith" | "minWith" | "First"
        | "FirstOrDefault" | "Last" | "LastOrDefault" | "Single" | "SingleOrDefault"
        | "ElementAt" | "Find" | "FindLast" | "MaxBy" | "MinBy" | "detect" | "min_by"
        | "max_by" | "min_by_key" | "max_by_key" | "sample" | "pop" | "shift" | "at" | "poll"
        | "firstWhere" | "lastWhere" | "singleWhere" | "removeLast" | "removeFirst" | "popLast"
        | "head" | "firstObject" | "lastObject" | "objectAtIndex" | "getFirst" | "getLast"
        | "nth" | "next" | "Dequeue" | "Pop" | "Peek" | "front" | "back" | "firstElement" => one,
        "enumerate" | "withIndex" | "enumerated" | "indexed" => Indexed,
        "zipWithIndex" => IndexedAfter,
        "zip" | "Zip" => Zipped,
        "flatten" | "flat" => Joined,
        "partition" if matches!(family, "rust" | "jvm" | "ruby") => Halves,
        "keys" | "keySet" | "Keys" | "into_keys" => Keys,
        "values" | "Values" | "values_mut" | "into_values" | "valuesIterator" => Values,
        "entries" | "items" | "entrySet" => Entries,
        "map" | "Select" | "mapIndexed" | "mapNotNull" | "compactMap" | "filter_map"
        | "find_map" | "filterMap" | "thenApply" | "then" | "mapToObj" => Mapped,
        "flatMap" | "SelectMany" | "flat_map" | "and_then" | "thenCompose" | "expand" => Flat,
        "collect" if family == "ruby" => Mapped,
        "collect" if family == "rust" => Same,
        _ => return None,
    })
}

/// Rust의 기본 매크로가 넘겨받은 코드를 실행하는가. 모르는 매크로면 `None`이다.
pub fn macro_keeps(name: &str) -> Option<bool> {
    match name {
        "format" | "format_args" | "print" | "println" | "eprint" | "eprintln" | "write"
        | "writeln" | "panic" | "assert" | "assert_eq" | "assert_ne" | "debug_assert"
        | "debug_assert_eq" | "debug_assert_ne" | "vec" | "matches" | "dbg" | "todo"
        | "unimplemented" | "unreachable" | "try" | "thread_local" | "assert_matches" | "ready"
        | "pin" => Some(true),
        "stringify" | "concat" | "compile_error" | "env" | "option_env" | "include"
        | "include_str" | "include_bytes" | "cfg" | "line" | "file" | "column" | "module_path" => {
            Some(false)
        }
        _ => None,
    }
}
