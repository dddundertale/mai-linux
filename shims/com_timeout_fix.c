#include <windows.h>
#include <stdint.h>

typedef LONG NTSTATUS;

typedef struct _MY_IO_STATUS_BLOCK {
    union {
        NTSTATUS Status;
        PVOID Pointer;
    };
    ULONG_PTR Information;
} MY_IO_STATUS_BLOCK;

typedef NTSTATUS (NTAPI *PFN_NtDeviceIoControlFile)(
    HANDLE FileHandle,
    HANDLE Event,
    PVOID ApcRoutine,
    PVOID ApcContext,
    MY_IO_STATUS_BLOCK *IoStatusBlock,
    ULONG IoControlCode,
    PVOID InputBuffer,
    ULONG InputBufferLength,
    PVOID OutputBuffer,
    ULONG OutputBufferLength
);

typedef ULONG (NTAPI *PFN_RtlNtStatusToDosError)(NTSTATUS Status);

typedef NTSTATUS (NTAPI *PFN_NtReadFile)(
    HANDLE FileHandle,
    HANDLE Event,
    PVOID ApcRoutine,
    PVOID ApcContext,
    MY_IO_STATUS_BLOCK *IoStatusBlock,
    PVOID Buffer,
    ULONG Length,
    PLARGE_INTEGER ByteOffset,
    PULONG Key
);

#ifndef IOCTL_SERIAL_SET_TIMEOUTS
#define IOCTL_SERIAL_SET_TIMEOUTS 0x001b001c
#endif

#define SERIAL_HANDLES_MAX 64

static PFN_NtDeviceIoControlFile pNtDeviceIoControlFile = NULL;
static PFN_NtReadFile pNtReadFile = NULL;
static PFN_RtlNtStatusToDosError pRtlNtStatusToDosError = NULL;
static HANDLE g_serial_handles[SERIAL_HANDLES_MAX];

static void track_serial_handle(HANDLE h) {
    if (!h || h == INVALID_HANDLE_VALUE) return;
    for (int i = 0; i < SERIAL_HANDLES_MAX; i++) {
        if (g_serial_handles[i] == h) return;
    }
    for (int i = 0; i < SERIAL_HANDLES_MAX; i++) {
        if (InterlockedCompareExchangePointer((PVOID *)&g_serial_handles[i], h, NULL) == NULL) {
            return;
        }
    }
    g_serial_handles[0] = h;
}

static BOOL is_serial_handle(HANDLE h) {
    if (!h || h == INVALID_HANDLE_VALUE) return FALSE;
    for (int i = 0; i < SERIAL_HANDLES_MAX; i++) {
        if (g_serial_handles[i] == h) return TRUE;
    }
    return FALSE;
}

static BOOL WINAPI Hooked_SetCommTimeouts(HANDLE hFile, LPCOMMTIMEOUTS lpCommTimeouts) {
    if (!lpCommTimeouts) {
        SetLastError(ERROR_INVALID_PARAMETER);
        return FALSE;
    }

    track_serial_handle(hFile);

    COMMTIMEOUTS fixed = *lpCommTimeouts;
    if (fixed.ReadIntervalTimeout == MAXDWORD) {
        if (fixed.ReadTotalTimeoutMultiplier == 0 && fixed.ReadTotalTimeoutConstant == 0) {
            fixed.ReadIntervalTimeout = 1;
            fixed.ReadTotalTimeoutMultiplier = 0;
            fixed.ReadTotalTimeoutConstant = 10;
        } else if (fixed.ReadTotalTimeoutMultiplier == MAXDWORD) {
            fixed.ReadIntervalTimeout = 2;
            fixed.ReadTotalTimeoutMultiplier = 0;
            if (fixed.ReadTotalTimeoutConstant == 0 || fixed.ReadTotalTimeoutConstant == MAXDWORD) {
                fixed.ReadTotalTimeoutConstant = 50;
            }
        }
    }

    if (!pNtDeviceIoControlFile) {
        HMODULE ntdll = GetModuleHandleA("ntdll.dll");
        if (ntdll) {
            pNtDeviceIoControlFile = (PFN_NtDeviceIoControlFile)GetProcAddress(ntdll, "NtDeviceIoControlFile");
            pRtlNtStatusToDosError = (PFN_RtlNtStatusToDosError)GetProcAddress(ntdll, "RtlNtStatusToDosError");
        }
    }
    if (!pNtDeviceIoControlFile) {
        SetLastError(ERROR_PROC_NOT_FOUND);
        return FALSE;
    }

    MY_IO_STATUS_BLOCK iosb;
    iosb.Status = 0;
    iosb.Information = 0;
    NTSTATUS st = pNtDeviceIoControlFile(
        hFile,
        NULL,
        NULL,
        NULL,
        &iosb,
        IOCTL_SERIAL_SET_TIMEOUTS,
        &fixed,
        sizeof(fixed),
        NULL,
        0
    );
    if (st < 0) {
        SetLastError(pRtlNtStatusToDosError ? pRtlNtStatusToDosError(st) : ERROR_GEN_FAILURE);
        return FALSE;
    }
    return TRUE;
}

static BOOL WINAPI Hooked_GetOverlappedResult(
    HANDLE hFile,
    LPOVERLAPPED lpOverlapped,
    LPDWORD lpNumberOfBytesTransferred,
    BOOL bWait
) {
    if (!lpOverlapped || !lpNumberOfBytesTransferred) {
        SetLastError(ERROR_INVALID_PARAMETER);
        return FALSE;
    }

    volatile const ULONG_PTR *p_internal = (volatile const ULONG_PTR *)&lpOverlapped->Internal;
    volatile const ULONG_PTR *p_high = (volatile const ULONG_PTR *)&lpOverlapped->InternalHigh;

    NTSTATUS st = (NTSTATUS)(*p_internal);
    if (st == 0x00000103 /* STATUS_PENDING */) {
        if (!bWait) {
            SetLastError(ERROR_IO_INCOMPLETE);
            return FALSE;
        }
        HANDLE wait_h = lpOverlapped->hEvent ? lpOverlapped->hEvent : hFile;
        WaitForSingleObject(wait_h, INFINITE);
        st = (NTSTATUS)(*p_internal);
    }

    *lpNumberOfBytesTransferred = (DWORD)(*p_high);
    if (is_serial_handle(hFile) &&
        (st == 0x00000102 /* STATUS_TIMEOUT */ || st == (NTSTATUS)0xC00000B5 /* STATUS_IO_TIMEOUT */)) {
        *lpNumberOfBytesTransferred = 0;
        return TRUE;
    }
    if (st < 0) {
        SetLastError(pRtlNtStatusToDosError ? pRtlNtStatusToDosError(st) : ERROR_GEN_FAILURE);
        return FALSE;
    }
    return TRUE;
}

static BOOL WINAPI Hooked_ReadFile(
    HANDLE hFile,
    LPVOID lpBuffer,
    DWORD nNumberOfBytesToRead,
    LPDWORD lpNumberOfBytesRead,
    LPOVERLAPPED lpOverlapped
) {
    if (!pNtReadFile) {
        HMODULE ntdll = GetModuleHandleA("ntdll.dll");
        if (ntdll) {
            pNtReadFile = (PFN_NtReadFile)GetProcAddress(ntdll, "NtReadFile");
            if (!pRtlNtStatusToDosError) {
                pRtlNtStatusToDosError = (PFN_RtlNtStatusToDosError)GetProcAddress(ntdll, "RtlNtStatusToDosError");
            }
        }
    }
    if (!pNtReadFile) {
        SetLastError(ERROR_PROC_NOT_FOUND);
        return FALSE;
    }

    /* Cap large serial reads (e.g. 4096B) to 18B (2x 9-byte touch frames) so 1000Hz touch streams never stall ReadFile */
    if (is_serial_handle(hFile) && nNumberOfBytesToRead > 18) {
        nNumberOfBytesToRead = 18;
    }

    if (lpNumberOfBytesRead) {
        *lpNumberOfBytesRead = 0;
    }

    if (lpOverlapped) {
        MY_IO_STATUS_BLOCK *iosb = (MY_IO_STATUS_BLOCK *)&lpOverlapped->Internal;
        iosb->Status = 0x00000103; /* STATUS_PENDING */
        iosb->Information = 0;
        LARGE_INTEGER offset;
        offset.LowPart = lpOverlapped->Offset;
        offset.HighPart = (LONG)lpOverlapped->OffsetHigh;
        NTSTATUS st = pNtReadFile(
            hFile, lpOverlapped->hEvent, NULL, NULL, iosb,
            lpBuffer, nNumberOfBytesToRead, &offset, NULL
        );
        if (st == 0x00000103 /* STATUS_PENDING */) {
            SetLastError(ERROR_IO_PENDING);
            return FALSE;
        }
        if (st < 0) {
            SetLastError(pRtlNtStatusToDosError ? pRtlNtStatusToDosError(st) : ERROR_GEN_FAILURE);
            return FALSE;
        }
        if (lpNumberOfBytesRead) {
            *lpNumberOfBytesRead = (DWORD)iosb->Information;
        }
        return TRUE;
    } else {
        MY_IO_STATUS_BLOCK iosb;
        iosb.Status = 0;
        iosb.Information = 0;
        NTSTATUS st = pNtReadFile(
            hFile, NULL, NULL, NULL, &iosb,
            lpBuffer, nNumberOfBytesToRead, NULL, NULL
        );
        if (st == 0x00000103 /* STATUS_PENDING */) {
            WaitForSingleObject(hFile, INFINITE);
            st = iosb.Status;
        }
        if (st == (NTSTATUS)0xC0000011 /* STATUS_END_OF_FILE */) {
            if (lpNumberOfBytesRead) *lpNumberOfBytesRead = 0;
            return TRUE;
        }
        if (st < 0) {
            SetLastError(pRtlNtStatusToDosError ? pRtlNtStatusToDosError(st) : ERROR_GEN_FAILURE);
            return FALSE;
        }
        if (lpNumberOfBytesRead) {
            *lpNumberOfBytesRead = (DWORD)iosb.Information;
        }
        return TRUE;
    }
}

static void patch_jump(void *target, void *dest) {
    if (!target || !dest || target == dest) return;
    DWORD old_prot = 0;
    if (!VirtualProtect(target, 16, PAGE_EXECUTE_READWRITE, &old_prot)) return;

    uint8_t *p = (uint8_t *)target;
    uint64_t addr = (uint64_t)(uintptr_t)dest;
    /* mov rax, addr; jmp rax */
    p[0] = 0x48;
    p[1] = 0xB8;
    for (int i = 0; i < 8; i++) {
        p[2 + i] = (uint8_t)((addr >> (i * 8)) & 0xFF);
    }
    p[10] = 0xFF;
    p[11] = 0xE0;

    VirtualProtect(target, 16, old_prot, &old_prot);
    FlushInstructionCache(GetCurrentProcess(), target, 16);
}

static void hook_export(HMODULE kb, HMODULE k32, const char *name, void *dest) {
    void *kb_addr = kb ? (void *)GetProcAddress(kb, name) : NULL;
    patch_jump(kb_addr, dest);
    void *k32_addr = k32 ? (void *)GetProcAddress(k32, name) : NULL;
    if (k32_addr && k32_addr != kb_addr) {
        patch_jump(k32_addr, dest);
    }
}

BOOL WINAPI DllMain(HINSTANCE hinst, DWORD reason, LPVOID reserved) {
    (void)reserved;
    if (reason == DLL_PROCESS_ATTACH) {
        DisableThreadLibraryCalls(hinst);
        HMODULE ntdll = GetModuleHandleA("ntdll.dll");
        if (ntdll) {
            pNtDeviceIoControlFile = (PFN_NtDeviceIoControlFile)GetProcAddress(ntdll, "NtDeviceIoControlFile");
            pNtReadFile = (PFN_NtReadFile)GetProcAddress(ntdll, "NtReadFile");
            pRtlNtStatusToDosError = (PFN_RtlNtStatusToDosError)GetProcAddress(ntdll, "RtlNtStatusToDosError");
        }
        HMODULE kb = GetModuleHandleA("kernelbase.dll");
        HMODULE k32 = GetModuleHandleA("kernel32.dll");
        hook_export(kb, k32, "SetCommTimeouts", (void *)Hooked_SetCommTimeouts);
        hook_export(kb, k32, "GetOverlappedResult", (void *)Hooked_GetOverlappedResult);
        hook_export(kb, k32, "ReadFile", (void *)Hooked_ReadFile);
    }
    return TRUE;
}
