import 'dart:convert';

/// Local organization only: IDs are the exact IDs exposed by the existing
/// peer list, never aliases, addresses guessed from labels or saved passwords.
class DeviceWorkspace {
  static const maxGroups = 50;
  static const maxMembers = 1000;
  static const maxNameLength = 48;
  static const maxStoredBytes = 512 * 1024;

  DeviceWorkspace._(Map<String, Set<String>> groups)
      : groups = Map.unmodifiable(groups
            .map((name, ids) => MapEntry(name, Set<String>.unmodifiable(ids))));

  factory DeviceWorkspace.empty() => DeviceWorkspace._({});
  final Map<String, Set<String>> groups;

  factory DeviceWorkspace.decode(String raw) {
    if (raw.isEmpty) return DeviceWorkspace.empty();
    if (raw.length > maxStoredBytes ||
        utf8.encode(raw).length > maxStoredBytes) {
      throw const FormatException('Workspace too large');
    }
    final value = jsonDecode(raw);
    if (value is! Map || value['version'] != 1 || value['groups'] is! List) {
      throw const FormatException('Invalid workspace');
    }
    final list = value['groups'] as List;
    if (list.length > maxGroups) {
      throw const FormatException('Too many groups');
    }
    final groups = <String, Set<String>>{};
    final names = <String>{};
    for (final item in list) {
      if (item is! Map || item['name'] is! String || item['ids'] is! List) {
        throw const FormatException('Invalid group');
      }
      final name = item['name'] as String;
      final ids = item['ids'] as List;
      if (!validName(name) ||
          !names.add(name.toLowerCase()) ||
          ids.length > maxMembers ||
          ids.any((id) => id is! String || !validId(id))) {
        throw const FormatException('Invalid group');
      }
      groups[name] = ids.cast<String>().toSet();
    }
    return DeviceWorkspace._(groups);
  }

  String encode() => jsonEncode({
        'version': 1,
        'groups': groups.entries
            .map((group) => {'name': group.key, 'ids': group.value.toList()})
            .toList(),
      });

  static bool validName(String name) =>
      name == name.trim() &&
      name.isNotEmpty &&
      name.runes.length <= maxNameLength &&
      !name.runes.any((n) => n < 32 || n == 127);

  static bool validId(String id) =>
      id.isNotEmpty &&
      id != '...' &&
      id.length <= 512 &&
      !id.runes.any((n) => n < 32 || n == 127);

  DeviceWorkspace create(String name, Iterable<String> members) {
    final trimmed = name.trim();
    _validateNewName(trimmed);
    if (groups.length >= maxGroups) throw StateError('Too many groups');
    final next = _copyGroups()..[trimmed] = _validatedMembers(members);
    return _bounded(next);
  }

  DeviceWorkspace rename(String oldName, String newName) {
    _requireGroup(oldName);
    final trimmed = newName.trim();
    if (oldName == trimmed) return this;
    _validateNewName(trimmed, except: oldName);
    return _bounded({
      for (final group in groups.entries)
        if (group.key == oldName)
          trimmed: group.value.toSet()
        else
          group.key: group.value.toSet(),
    });
  }

  DeviceWorkspace delete(String name) {
    _requireGroup(name);
    return _bounded(_copyGroups()..remove(name));
  }

  DeviceWorkspace addMembers(String name, Iterable<String> ids) {
    _requireGroup(name);
    final copy = _copyGroups();
    copy[name] = _validatedMembers({...copy[name]!, ...ids});
    return _bounded(copy);
  }

  DeviceWorkspace removeMember(String name, String id) {
    _requireGroup(name);
    final copy = _copyGroups();
    copy[name]!.remove(id);
    return _bounded(copy);
  }

  void _requireGroup(String name) {
    if (!groups.containsKey(name)) throw StateError('Group not found');
  }

  void _validateNewName(String name, {String? except}) {
    if (!validName(name)) throw StateError('Invalid group name');
    if (groups.keys.any(
        (key) => key != except && key.toLowerCase() == name.toLowerCase())) {
      throw StateError('Duplicate group name');
    }
  }

  static Set<String> _validatedMembers(Iterable<String> members) {
    final result = <String>{};
    for (final id in members) {
      if (!validId(id)) throw StateError('Invalid device ID');
      result.add(id);
      if (result.length > maxMembers) throw StateError('Too many devices');
    }
    return result;
  }

  Map<String, Set<String>> _copyGroups() =>
      groups.map((name, ids) => MapEntry(name, ids.toSet()));

  DeviceWorkspace _bounded(Map<String, Set<String>> groups) {
    final workspace = DeviceWorkspace._(groups);
    if (utf8.encode(workspace.encode()).length > maxStoredBytes) {
      throw StateError('Workspace too large');
    }
    return workspace;
  }
}

/// All edits are serialized and read the persisted value immediately before
/// updating. A corrupt cache or rejected write never reports success nor
/// silently replaces existing groups.
class DeviceWorkspaceStore {
  DeviceWorkspaceStore({required this.read, required this.write});
  static const optionKey = 'local-device-workspace-v1';
  final String Function() read;
  final Future<void> Function(String) write;

  Future<void> _tail = Future.value();

  Future<DeviceWorkspace> load() async {
    await _tail;
    return DeviceWorkspace.decode(read());
  }

  Future<DeviceWorkspace> update(
      DeviceWorkspace Function(DeviceWorkspace) change) {
    final result = _tail.then((_) async {
      final previous = DeviceWorkspace.decode(read());
      final next = change(previous);
      final encoded = next.encode();
      if (encoded == previous.encode()) return previous;
      await write(encoded);
      final confirmed = DeviceWorkspace.decode(read());
      if (confirmed.encode() != encoded) {
        throw StateError('Workspace write not confirmed');
      }
      return confirmed;
    });
    _tail = result.then<void>((_) {}, onError: (Object _, StackTrace __) {});
    return result;
  }
}
