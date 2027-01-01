// A minimal CDB: runs a program in the debugger engine that is part of Windows, with the commands of a
// script. tests/debuginfo.py uses it if the real one is not installed.
// Usage: cdb -lines -cf <script> <program>
#include <windows.h>
#include <dbghelp.h>
#include <dbgeng.h>
#include <stdio.h>
#include <string>
#include <fstream>
struct Out : IDebugOutputCallbacks {
  STDMETHOD(QueryInterface)(REFIID i, void **p) { if (i == __uuidof(IUnknown) || i == __uuidof(IDebugOutputCallbacks)) { *p = this; return S_OK; } *p = 0; return E_NOINTERFACE; }
  STDMETHOD_(ULONG, AddRef)() { return 1; }
  STDMETHOD_(ULONG, Release)() { return 1; }
  STDMETHOD(Output)(ULONG, PCSTR t) { fputs(t, stdout); fflush(stdout); return S_OK; }
} out;
#pragma comment(lib, "version.lib")
int main(int n, char **a) {
  if (n < 5) {
    // Later versions of the engine come with the real CDB only, so this tells which one is here.
    static char info[1 << 16]; VS_FIXEDFILEINFO *v; UINT size;
    if (!GetFileVersionInfoA("dbghelp.dll", 0, sizeof info, info) || !VerQueryValueA(info, "\\", (void **)&v, &size)) return 2;
    printf("cdb version %d.%d.%d.%d\n", HIWORD(v->dwFileVersionMS), LOWORD(v->dwFileVersionMS), HIWORD(v->dwFileVersionLS), LOWORD(v->dwFileVersionLS));
    return 0;
  }
  IDebugClient *c; IDebugControl *k; IDebugSymbols *s;
  if (DebugCreate(__uuidof(IDebugClient), (void **)&c)) return 2;
  c->QueryInterface(__uuidof(IDebugControl), (void **)&k);
  c->QueryInterface(__uuidof(IDebugSymbols), (void **)&s);
  c->SetOutputCallbacks(&out);
  k->AddEngineOptions(DEBUG_ENGOPT_INITIAL_BREAK);
  s->AddSymbolOptions(SYMOPT_LOAD_LINES);
  HRESULT h = c->CreateProcess(0, a[4], DEBUG_ONLY_THIS_PROCESS);
  if (h) { printf("create %lx\n", h); return 2; }
  if (h = k->WaitForEvent(0, 60000)) { printf("wait %lx\n", h); return 2; }
  std::ifstream f(a[3]); std::string l;
  while (std::getline(f, l)) {
    if (!l.empty() && l.back() == '\r') l.pop_back();
    printf("0:000> %s\n", l.c_str()); fflush(stdout);
    if (l == "q" || l == "qq") break;
    k->Execute(DEBUG_OUTCTL_THIS_CLIENT, l.c_str(), DEBUG_EXECUTE_NOT_LOGGED);
    ULONG st;
    bool ran = false;
    while (k->GetExecutionStatus(&st) == S_OK && st != DEBUG_STATUS_BREAK && st != DEBUG_STATUS_NO_DEBUGGEE) {
      if (h = k->WaitForEvent(0, 60000)) { printf("wait %lx\n", h); break; }
      ran = true;
    }
    if (ran && st == DEBUG_STATUS_BREAK) k->OutputCurrentState(DEBUG_OUTCTL_THIS_CLIENT, DEBUG_CURRENT_DEFAULT);
    if (st == DEBUG_STATUS_NO_DEBUGGEE) break;
  }
  c->TerminateProcesses(); c->EndSession(DEBUG_END_ACTIVE_TERMINATE);
  return 0;
}
